import assert from 'node:assert/strict';
import { readdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import textmate from 'vscode-textmate';
import oniguruma from 'vscode-oniguruma';

const require = createRequire(import.meta.url);
const wasm = await readFile(require.resolve('vscode-oniguruma/release/onig.wasm'));
await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
const grammarPath = new URL('../syntaxes/zeo.tmLanguage.json', import.meta.url);
const registry = new textmate.Registry({
  onigLib: Promise.resolve({
    createOnigScanner: patterns => new oniguruma.OnigScanner(patterns),
    createOnigString: text => new oniguruma.OnigString(text),
  }),
  loadGrammar: async scope => scope === 'source.zeo'
    ? textmate.parseRawGrammar(await readFile(grammarPath, 'utf8'), grammarPath.pathname)
    : null,
});
const grammar = await registry.loadGrammar('source.zeo');

function tokenize(source) {
  let state = textmate.INITIAL;
  return source.split('\n').map(line => {
    const result = grammar.tokenizeLine(line, state);
    assert.equal(result.stoppedEarly, false);
    state = result.ruleStack;
    return result.tokens.map(token => ({
      text: line.slice(token.startIndex, token.endIndex),
      scopes: token.scopes,
    }));
  });
}

function expectScope(source, word, scope) {
  const tokens = tokenize(source).flat();
  assert.ok(tokens.some(token => token.text === word && token.scopes.includes(scope)),
    `${JSON.stringify(word)} should have ${scope}: ${JSON.stringify(tokens)}`);
}

test('declarations, generics, lifetimes, and primitive widths', () => {
  const source = "pub fn borrow<'a, T: Value>(value: &'a T) -> &'a T { return value; }";
  expectScope(source, 'borrow', 'entity.name.function.zeo');
  expectScope(source, "'a", 'entity.name.label.lifetime.zeo');
  expectScope(source, 'return', 'keyword.control.zeo');
  expectScope('fn    spaced() -> void {}', 'spaced', 'entity.name.function.zeo');
  for (const type of ['i1', 'u7', 'i32', 'u99', 'i100', 'i119', 'u128', 'usize', 'f64', 'bool', 'void']) {
    expectScope(`const x: ${type};`, type, 'support.type.primitive.zeo');
  }
  for (const name of ['i0', 'u129', 'i320', 'i32_suffix', 'falsehood']) {
    assert.ok(tokenize(name).flat().every(token => token.scopes.length === 1));
  }
});

test('named declarations and assertion helpers', () => {
  expectScope('test "checks path" { test.expect(true); }', 'test', 'storage.type.function.zeo');
  expectScope('test "checks path" { test.expect(true); }', '"checks path"', 'entity.name.function.zeo');
  expectScope('test.expect(true)', 'test', 'support.other.namespace.zeo');
});

test('C++ import keywords and selected types', () => {
  const source = 'cpp import math from "math.hpp" { demo::Accumulator; std::vector<int32_t> as IntVector; }';
  expectScope(source, 'cpp', 'storage.modifier.zeo');
  expectScope(source, 'import', 'keyword.control.zeo');
  expectScope(source, 'math', 'entity.name.namespace.zeo');
  expectScope(source, 'from', 'keyword.control.zeo');
  expectScope(source, 'math.hpp', 'string.quoted.double.zeo');
  const short = 'cpp import kalman from "SimpleKalmanFilter.h";';
  expectScope(short, 'kalman', 'entity.name.namespace.zeo');
  expectScope(short, 'SimpleKalmanFilter.h', 'string.quoted.double.zeo');
});

test('C header import keywords', () => {
  const source = 'c import hash from "xxhash.h" { XXH32; macro VERSION; value State as HashState; }';
  expectScope(source, 'c', 'storage.modifier.zeo');
  expectScope(source, 'import', 'keyword.control.zeo');
  expectScope(source, 'from', 'keyword.control.zeo');
  for (const keyword of ['macro', 'value', 'as']) {
    expectScope(source, keyword, 'keyword.control.zeo');
  }
});

test('quoted URLs do not turn into comments', () => {
  const lines = tokenize('const url = "http://example.com/a:b"; // actual comment\nfn next() {}');
  assert.ok(lines[0].some(token => token.text.includes('http://example.com/a:b') && token.scopes.includes('string.quoted.double.zeo')));
  assert.ok(lines[0].some(token => token.text.includes('actual comment') && token.scopes.includes('comment.line.double-slash.zeo')));
  assert.ok(lines[1].some(token => token.text === 'next' && token.scopes.includes('entity.name.function.zeo')));
  const escaped = tokenize('const url = "http://a\\\"//b"; return 1;')[0];
  assert.ok(escaped.some(token => token.text === '\\"' && token.scopes.includes('constant.character.escape.zeo')));
  assert.ok(escaped.some(token => token.text === 'return' && token.scopes.includes('keyword.control.zeo')));
});

test('byte characters remain distinct from lifetimes', () => {
  expectScope("const slash: u8 = b'/';", "b'/'", 'constant.character.byte.zeo');
  expectScope("const quote: u8 = b'\\'';", "b'\\''", 'constant.character.byte.zeo');
  expectScope("fn borrow<'a>(x: &'a u8) {}", "'a", 'entity.name.label.lifetime.zeo');
});

test('schemas, generated functions, and generic calls', () => {
  expectScope('schema Shape = reflect.fields(Source);', 'Shape', 'entity.name.type.zeo');
  expectScope('comptime struct Packet = reflect.record(Shape);', 'Packet', 'entity.name.type.zeo');
  expectScope('comptime fn total(value: &Packet) -> i32 = reflect.sum(Shape);', 'total', 'entity.name.function.zeo');
  expectScope('score::<Packet, comptime 1>(&packet)', 'score', 'entity.name.function.call.zeo');
  expectScope('reflect.fields(Source)', 'reflect', 'support.other.namespace.zeo');
  expectScope('return Result<i32, AllocError>;', 'Result', 'support.type.zeo');
});

test('numeric bases, exponents, operators, and boundaries', () => {
  for (const literal of ['0', '42', '1_024', '0xff', '0b1010', '0o755', '1.25', '1e3', '1.2e-3', '9E+10']) {
    expectScope(`return ${literal};`, literal, 'constant.numeric.zeo');
  }
  expectScope('left >> right', '>>', 'keyword.operator.zeo');
  assert.ok(tokenize('value42').flat().every(token => !token.scopes.includes('constant.numeric.zeo')));
});

test('comments mask syntax and recover across lines without nesting', () => {
  const lines = tokenize("/* fn fake() -> i32\nstill /* comment */ const real = 42; // return false\nfn next<'a>() {} ");
  assert.ok(lines[0].every(token => token.scopes.includes('comment.block.zeo')));
  assert.ok(lines[1].some(token => token.text === 'const' && token.scopes.includes('storage.type.zeo')));
  assert.ok(lines[1].some(token => token.text.includes('return false') && token.scopes.includes('comment.line.double-slash.zeo')));
  assert.ok(lines[2].some(token => token.text === 'next' && token.scopes.includes('entity.name.function.zeo')));
});

async function* exampleSources(directory) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    if (entry.isDirectory() && !['vendor', 'build', 'target'].includes(entry.name)) {
      yield* exampleSources(new URL(entry.name + '/', directory));
    } else if (entry.isFile() && entry.name.endsWith('.zeo')) {
      yield new URL(entry.name, directory);
    }
  }
}

test('repository examples tokenize through the EOF sentinel', async () => {
  let checked = 0;
  for await (const file of exampleSources(new URL('../../../examples/', import.meta.url))) {
    const source = await readFile(file, 'utf8');
    const lines = tokenize(source + '\nfn sentinel() -> i32 { return 0; }');
    assert.ok(lines.at(-1).some(token => token.text === 'sentinel'
      && token.scopes.includes('entity.name.function.zeo')), file.pathname);
    checked++;
  }
  assert.ok(checked > 0);
});

test('recent builtins, byte strings, operators, and representation modifiers', () => {
  expectScope("SmallCString<'a, 16>", 'SmallCString', 'support.type.zeo');
  expectScope('AsyncTask', 'AsyncTask', 'support.type.zeo');
  expectScope('intrinsic.text.c_string_into(&mut buffer, value)', 'intrinsic', 'support.other.namespace.zeo');
  expectScope('intrinsic.text.c_string_into(&mut buffer, value)', 'c_string_into', 'entity.name.function.call.zeo');
  expectScope('intrinsic.mem.slice_from_raw(lease, address, length)', 'slice_from_raw', 'entity.name.function.call.zeo');
  expectScope('b"bytes"', 'b"', 'string.quoted.double.zeo');
  for (const operator of ['..=', '..', '<<=', '>>=', '+=', '-=', '*=', '/=', '%=', '&=', '|=', '^=']) {
    expectScope('a ' + operator + ' b', operator, 'keyword.operator.zeo');
  }
  expectScope('repr(C, packed) struct Packet(u32);', 'packed', 'storage.modifier.zeo');
  expectScope('repr(C, align(8)) struct Packet(u32);', 'align', 'storage.modifier.zeo');
});

test('foreign import keywords are contextual and nested blocks close', () => {
  const foreign = [
    'cpp import api from "api.hpp" {',
    '  catch demo::Error as Error;',
    '  capture what;',
    '  value demo::Point;',
    '  demo::Box { new(); operator()() const as read; }',
    '  macro BUILD;',
    '}',
  ].join('\n');
  for (const keyword of ['catch', 'capture', 'what', 'value', 'new', 'operator', 'const', 'as', 'macro']) {
    expectScope(foreign, keyword, 'keyword.control.zeo');
  }
  expectScope(foreign, '::', 'punctuation.separator.zeo');
  expectScope('c import api from "api.h" { macro BUILD as Version; }', 'macro', 'keyword.control.zeo');
  for (const name of ['value', 'catch', 'capture', 'what', 'macro', 'operator', 'new', 'packed', 'align']) {
    const tokens = tokenize(foreign + '\nvar ' + name + ' = 0;').at(-1);
    assert.ok(tokens.some(token => token.text.includes(name) && token.scopes.length === 1), name);
  }
});

test('manifest and editing rules connect .zeo files without closing lifetimes', async () => {
  const manifest = JSON.parse(await readFile(new URL('../package.json', import.meta.url), 'utf8'));
  const config = JSON.parse(await readFile(new URL('../language-configuration.json', import.meta.url), 'utf8'));
  const rawGrammar = JSON.parse(await readFile(grammarPath, 'utf8'));
  assert.equal(manifest.contributes.grammars[0].scopeName, rawGrammar.scopeName);
  assert.deepEqual(manifest.contributes.languages[0].extensions, ['.zeo']);
  assert.equal(config.comments.lineComment, '//');
  assert.ok(config.autoClosingPairs.every(pair => pair.open !== "'"));
  assert.deepEqual("'borrow".match(new RegExp(config.wordPattern))?.[0], "'borrow");
});


test('tuple structs, repr(transparent), Eq/Ord, comptime if, and newer builtins tokenize cleanly', () => {
  const source = [
    'repr(transparent) derive(Eq, Ord) pub struct Port(u16);',
    'fn check<T: Copy>(ptr: RawPtr<T>, m: &Mutex<i32>, sock: &TcpListener) -> bool {',
    '  comptime if (std.comptime.is_wasm()) { return false; }',
    '  return std.os.cpu_count() > 0 && std.sync.arc_count(&Arc<i32> { }) == 0 && std.net.ok();',
    '}',
  ].join('\n');
  expectScope(source, 'transparent', 'storage.modifier.zeo');
  expectScope(source, 'derive', 'storage.modifier.zeo');
  expectScope(source, 'Eq', 'support.type.zeo');
  expectScope(source, 'Ord', 'support.type.zeo');
  expectScope(source, 'Copy', 'support.type.zeo');
  expectScope(source, 'RawPtr', 'support.type.zeo');
  expectScope(source, 'Mutex', 'support.type.zeo');
  expectScope(source, 'TcpListener', 'support.type.zeo');
  expectScope(source, 'Arc', 'support.type.zeo');
  expectScope(source, 'std', 'support.other.namespace.zeo');
  expectScope(source, 'comptime', 'storage.modifier.zeo');
  expectScope(source, 'comptime', 'support.other.namespace.zeo');
  expectScope(source, 'os', 'support.other.namespace.zeo');
  expectScope(source, 'sync', 'support.other.namespace.zeo');
  expectScope(source, 'net', 'support.other.namespace.zeo');
});

test('all primitive widths and scalar names have primitive scope', () => {
  const scope = 'support.type.primitive.zeo';
  for (const name of ['f32', 'f64', 'bool', 'void', 'isize', 'usize']) {
    expectScope(name, name, scope);
  }
  for (const prefix of ['i', 'u']) {
    for (let width = 0; width <= 256; width++) {
      const name = prefix + width;
      assert.equal(tokenize(name).flat().some(token => token.text === name && token.scopes.includes(scope)),
        width >= 1 && width <= 128, name);
    }
  }
  for (const name of ['i01', 'f128', 'b32', 'usize_suffix']) {
    assert.ok(tokenize(name).flat().every(token => !token.scopes.includes(scope)), name);
  }
});

test('multiline foreign imports retain contextual scopes only through the import', () => {
  const cpp = [
    'cpp import api',
    'from "api.hpp"',
    '{',
    '  Widget { operator()() const as read; operator[](int) const as at; }',
    '  macro VERSION;',
    '}',
  ].join('\n');
  const c = 'c import api\nfrom "api.h" {\n  macro VERSION;\n}';
  for (const source of [cpp, c]) {
    expectScope(source, 'api', 'entity.name.namespace.zeo');
    expectScope(source, 'from', 'keyword.control.zeo');
    expectScope(source, 'macro', 'keyword.control.zeo');
  }
  expectScope(cpp, 'operator', 'keyword.control.zeo');
  for (const source of [cpp, c, 'cpp import api from "api.hpp";']) {
    for (const name of ['value', 'catch', 'capture', 'what', 'macro', 'operator']) {
      const tokens = tokenize(source + '\nvar ' + name + ' = 0;').at(-1);
      assert.ok(tokens.some(token => token.text.includes(name) && token.scopes.length === 1), name);
    }
  }
});
