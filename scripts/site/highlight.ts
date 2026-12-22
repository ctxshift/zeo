import type { IGrammar } from '../../editors/vscode/node_modules/vscode-textmate';
import { zeoTokenStyle } from "../../site/zeo-token-style.mjs";
// Build-time renderer. Read [language, source] pairs and return HTML fragments.
import { spawn } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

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

function render(grammar: IGrammar, source: string, data: number[], legend: string[], zeo: boolean) {
  const semantic = new Map();
  let row = 0, column = 0;
  for (let i = 0; i < data.length; i += 5) {
    row += data[i];
    column = (data[i] ? 0 : column) + data[i + 1];
    if (!semantic.has(row)) semantic.set(row, []);
    semantic.get(row).push([column, column + data[i + 2], legend[data[i + 3]]]);
  }
  let state = tm.INITIAL;
  return source.split('\n').map((line, index) => {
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

export async function highlight(blocks: [string, string][]) {
  const directory = await mkdtemp(join(tmpdir(), 'zeo-docs-'));
  const uri = pathToFileURL(join(directory, 'snippet.zeo')).href;
  const server = spawn('cargo', ['run', '--quiet', '--locked', '--bin', 'zeo-lsp'], {
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const connection = rpc.createMessageConnection(new rpc.StreamMessageReader(server.stdout), new rpc.StreamMessageWriter(server.stdin));
  connection.listen();
  try {
    const { capabilities } = await connection.sendRequest('initialize', { processId: process.pid, rootUri: null, capabilities: {} });
    await connection.sendNotification('initialized', {});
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
        await connection.sendNotification('textDocument/didOpen', { textDocument: { ...doc, languageId: 'zeo', text } });
      } else {
        await connection.sendNotification('textDocument/didChange', { textDocument: doc, contentChanges: [{ text }] });
      }
      const deadline = Date.now() + 45000;
      while (true) {
        try {
          const tokens = await connection.sendRequest('textDocument/semanticTokens/full', { textDocument: { uri } });
          output.push(render(grammar, text, tokens.data, capabilities.semanticTokensProvider.legend.tokenTypes, true));
          break;
        } catch (error) {
          if (!(error instanceof Error && 'code' in error) || error.code !== -32801 || Date.now() >= deadline) throw error;
          await delay(35);
        }
      }
    }
    await connection.sendRequest('shutdown');
    await connection.sendNotification('exit');
    return output;
  } finally {
    connection.dispose();
    server.stdin.end();
    await rm(directory, { recursive: true, force: true });
  }
}
