import type { IGrammar } from '../../editors/vscode/node_modules/vscode-textmate';
import type { MessageConnection } from '../../editors/vscode/node_modules/vscode-jsonrpc/node';
import { zeoTokenStyle } from "../../site/zeo-token-style.mjs";
// Build-time renderer. Read [language, source] pairs and return HTML fragments.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { pathToFileURL } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const require = createRequire(new URL('../../editors/vscode/package.json', import.meta.url));
const tm = require('vscode-textmate');
const onig = require('vscode-oniguruma');
const rpc = require('vscode-jsonrpc/node');
await onig.loadWASM(await readFile(require.resolve('vscode-oniguruma/release/onig.wasm')));
const grammarPath = require.resolve('./syntaxes/zeo.tmLanguage.json');
const grammars = new Map();
for (const name of ['toml', 'shellscript', 'nushell', 'powershell']) {
  const { default: definitions } = await import(pathToFileURL(require.resolve('@shikijs/langs/' + name)).href);
  for (const definition of definitions) grammars.set(definition.scopeName, definition);
}
grammars.set('source.zeo', tm.parseRawGrammar(await readFile(grammarPath, 'utf8'), grammarPath));
const registry = new tm.Registry({
  onigLib: Promise.resolve(onig),
  loadGrammar: async (scope: string) => grammars.get(scope) ?? null,
});
const scopes: Record<string, string> = { zeo: 'source.zeo', toml: 'source.toml', bash: 'source.shell', sh: 'source.shell',
  shell: 'source.shell', powershell: 'source.powershell', nu: 'source.nushell' };

const shellAndTomlPalette: [RegExp, string][] = [
  [/comment/, 'comment'], [/^string/, 'string'], [/^constant/, 'constant'],
  [/function|command.name/, 'function'], [/table|section|namespace/, 'namespace'],
  [/variable|property|key\.|^support.type/, 'property'], [/^keyword|^storage/, 'keyword'],
];

export function semanticRanges(lines: string[], data: number[], legend: string[]) {
  if (!Array.isArray(data) || data.length % 5 !== 0 ||
      !data.every(value => Number.isInteger(value) && value >= 0 && value <= 0x7fffffff)) {
    throw Error('zeo-lsp returned malformed semantic tokens');
  }
  const semantic = new Map();
  let row = 0, column = 0;
  for (let i = 0; i < data.length; i += 5) {
    row += data[i];
    column = (data[i] ? 0 : column) + data[i + 1];
    if (row >= lines.length || !data[i + 2] || column + data[i + 2] > lines[row].length ||
        data[i + 3] >= legend.length) {
      throw Error(`zeo-lsp returned out-of-range semantic tokens at ${row}:${column}, length ${data[i + 2]}, type ${data[i + 3]}, document length ${lines.length} lines`);
    }
    if (!semantic.has(row)) semantic.set(row, []);
    semantic.get(row).push([column, column + data[i + 2], legend[data[i + 3]]]);
  }
  return semantic;
}

function render(grammar: IGrammar, source: string, data: number[], legend: string[], zeo: boolean) {
  const lines = source.split('\n');
  const semantic = semanticRanges(lines, data, legend);
  let state = tm.INITIAL;
  return lines.map((line, index) => {
    const result = grammar.tokenizeLine(line, state);
    state = result.ruleStack;
    const symbols = semantic.get(index) ?? [];
    const lexical = result.tokens.map(token => [
      token.startIndex, Math.min(line.length, token.endIndex),
      zeo ? zeoTokenStyle(token.scopes.at(-1) ?? "")
        : shellAndTomlPalette.find(([pattern]) => token.scopes.some(scope => pattern.test(scope)))?.[1],
    ]);
    const ranges = [...symbols, ...lexical];
    const bounds = [...new Set([0, line.length, ...ranges.flatMap(([a, b]) => [a, b])])].sort((a,b) => a-b);
    return bounds.slice(1).map((end, i) => {
      const start = bounds[i];
      const style = ranges.find(([a,b]) => a <= start && end <= b)?.[2];
      const text = line.slice(start, end).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
      return style ? `<span class="tok-${style}">${text}</span>` : text;
    }).join('');
  }).join('\n');
}

const requestTimeout = 45_000;
type ServerCapabilities = { textDocumentSync?: { change?: number }; semanticTokensProvider?: { full?: unknown; legend?: { tokenTypes?: unknown } } };

export function siteLegend(capabilities?: ServerCapabilities): string[] {
  const provider = capabilities?.semanticTokensProvider;
  const legend = provider?.legend?.tokenTypes;
  if (provider?.full !== true || !Array.isArray(legend) || !legend.length ||
      !legend.every(type => typeof type === 'string' && /^[a-zA-Z][\w-]*$/.test(type))) {
    throw Error('zeo-lsp did not advertise full semantic tokens');
  }
  if (capabilities?.textDocumentSync?.change !== 2) {
    throw Error('Expected self-hosted zeo-lsp with incremental document sync');
  }
  return legend;
}

async function within<T>(work: Promise<T>, operation: string, timeout = requestTimeout): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([work, new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(Error(`zeo-lsp timed out during ${operation}`)), timeout);
    })]);
  } finally {
    clearTimeout(timer);
  }
}

export async function highlight(blocks: [string, string][], lsp: string) {
  const directory = await mkdtemp(join(tmpdir(), 'zeo-docs-'));

  const uri = pathToFileURL(join(directory, 'snippet.zeo')).href;
  const server = spawn(resolve(lsp), [], { stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true });
  // A late pipe error can arrive after the RPC connection is disposed.
  server.stdin.on('error', () => {});
  const closed = new Promise<Error | undefined>(done => {
    server.once('error', error => done(Error(`Could not launch zeo-lsp: ${error.message}`)));
    server.once('close', (code, signal) => done(code === 0 ? undefined : Error(`zeo-lsp exited with ${signal ?? `status ${code}`}`)));
  });
  let connection: MessageConnection | undefined;
  try {
    try {
      await once(server, 'spawn');
    } catch (error) {
      throw Error(`Could not launch zeo-lsp: ${(error as Error).message}`);
    }
    connection = rpc.createMessageConnection(new rpc.StreamMessageReader(server.stdout), new rpc.StreamMessageWriter(server.stdin));
    const stopped = closed.then(error => { throw error ?? Error('zeo-lsp exited before replying'); });
    function exchange<T>(work: Promise<T>, method: string, timeout?: number) {
      return within(Promise.race([work, stopped]), method, timeout);
    }
    connection.listen();
    const { capabilities } = await exchange<{ capabilities?: ServerCapabilities }>(connection.sendRequest('initialize', {
      processId: process.pid, rootUri: null, capabilities: {},
    }), 'initialize');
    const legend = siteLegend(capabilities);
    await exchange(connection.sendNotification('initialized', {}), 'initialized');
    const output: string[] = [];
    let version = 0;
    for (const [language, text] of blocks) {
      const grammar = await registry.loadGrammar(scopes[language]);
      if (language !== 'zeo') {
        output.push(render(grammar, text, [], [], false));
        continue;
      }
      const doc = { uri, version: ++version };
      if (version === 1) {
        await exchange(connection.sendNotification('textDocument/didOpen', {
          textDocument: { ...doc, languageId: 'zeo', text },
        }), 'textDocument/didOpen');
      } else {
        await exchange(connection.sendNotification('textDocument/didChange', {
          textDocument: doc, contentChanges: [{ text }],
        }), 'textDocument/didChange');
      }
      const method = 'textDocument/semanticTokens/full';
      const deadline = Date.now() + requestTimeout;
      while (true) {
        try {
          const tokens = await exchange<{ data?: number[] } | null>(connection.sendRequest(method, {
            textDocument: { uri },
          }), method, Math.max(1, deadline - Date.now()));
          if (!tokens?.data) {
            throw Error('zeo-lsp returned malformed semantic tokens');
          }
          output.push(render(grammar, text, tokens.data, legend, true));
          break;
        } catch (error) {
          if (!(error instanceof Error && 'code' in error) || error.code !== -32801 || Date.now() >= deadline) throw error;
          await delay(35);
        }
      }
    }
    await exchange(connection.sendRequest('shutdown'), 'shutdown');
    await within(connection.sendNotification('exit'), 'exit notification');
    server.stdin.end();
    const error = await within(closed, 'exit');
    if (error) throw error;
    return output;
  } finally {
    connection?.dispose();
    if (server.exitCode === null && server.signalCode === null) server.kill('SIGKILL');
    await rm(directory, { recursive: true, force: true });
  }
}
