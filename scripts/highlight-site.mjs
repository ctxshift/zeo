// Build-time renderer. Read Zeo blocks as JSON on stdin and return HTML fragments.
import { spawn } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { json } from 'node:stream/consumers';
import { pathToFileURL } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const require = createRequire(new URL('../editors/vscode/package.json', import.meta.url));
const tm = require('vscode-textmate');
const onig = require('vscode-oniguruma');
const rpc = require('vscode-jsonrpc/node');
await onig.loadWASM(await readFile(require.resolve('vscode-oniguruma/release/onig.wasm')));
const grammarPath = require.resolve('./syntaxes/zeo.tmLanguage.json');
const registry = new tm.Registry({
  onigLib: Promise.resolve(onig),
  loadGrammar: async () => tm.parseRawGrammar(await readFile(grammarPath, 'utf8'), grammarPath),
});
const grammar = await registry.loadGrammar('source.zeo');

const palette = [
  [/^comment/, 'comment'], [/^string|^constant.character/, 'string'],
  [/^constant/, 'constant'], [/^entity.name.function/, 'function'],
  [/^support.type|^entity.name.type|^variable.language/, 'type'],
  [/namespace/, 'namespace'], [/^storage|^keyword.control/, 'keyword'],
];

function render(source, data, legend) {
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
      palette.find(([pattern]) => pattern.test(token.scopes.at(-1)))?.[1],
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

const blocks = await json(process.stdin);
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
  const output = [];
  for (const [i, text] of blocks.entries()) {
    const doc = { uri, version: i + 1 };
    if (i === 0) {
      await connection.sendNotification('textDocument/didOpen', { textDocument: { ...doc, languageId: 'zeo', text } });
    } else {
      await connection.sendNotification('textDocument/didChange', { textDocument: doc, contentChanges: [{ text }] });
    }
    const deadline = Date.now() + 45000;
    while (true) {
      try {
        const tokens = await connection.sendRequest('textDocument/semanticTokens/full', { textDocument: { uri } });
        output.push(render(text, tokens.data, capabilities.semanticTokensProvider.legend.tokenTypes));
        break;
      } catch (error) {
        if (error.code !== -32801 || Date.now() >= deadline) throw error;
        await delay(35);
      }
    }
  }
  await connection.sendRequest('shutdown');
  await connection.sendNotification('exit');
  process.stdout.write(JSON.stringify(output));
} finally {
  connection.dispose();
  server.stdin.end();
  await rm(directory, { recursive: true, force: true });
}
