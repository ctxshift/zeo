import { spawnSync } from 'node:child_process';
import { isDeepStrictEqual } from 'node:util';
import { createHash } from 'node:crypto';
import { copyFileSync, cpSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

const [seedArg, driverArg, outArg, seedDigest, cacheArg, extra] = process.argv.slice(2);
if (!cacheArg || !seedDigest || extra || !/^[0-9a-f]{64}$/i.test(seedDigest)) {
    throw new Error('usage: node benchmarks/tests/compiler/comptime_qualification.mjs SEED DRIVER OUT SEED_SHA256 PACKAGE_CACHE');
}
const runtime = resolve('.');
const cache = resolve(cacheArg);
const suffix = process.platform === 'win32' ? '.exe' : '';
const seed = resolve(seedArg);
const driver = resolve(driverArg);
const out = resolve(outArg);
const digest = (path) => createHash('sha256').update(readFileSync(path)).digest('hex');
if (digest(seed) !== seedDigest.toLowerCase()) throw new Error('unexpected seed digest');
mkdirSync(out);

const intrinsic = 'use intrinsic;\n';
const main = 'fn main() -> i32 { return 0; }\n';
const input = (name = 'X') => intrinsic + 'const VALUE: i32 = intrinsic.comptime.input.' + name + '();\n' +
    'fn main() -> i32 { return VALUE; }\n';
const inputs = ['--comptime-input', 'X=flag.txt'];
const evalBody = (type, expr) => intrinsic + 'fn f() -> ' + type + ' { return intrinsic.comptime.eval(' + expr + '); }\n';
const stat = 'static N: i32 = 1;\nfn main() -> i32 { return N; }\n';
const repeat = (count, value) => 'static N: [u8; ' + count + '] = [' + value + '; ' + count + '];\n' + main;
const target = intrinsic + 'const WIDTH: u8 = intrinsic.comptime.pointer_bits();\n' +
    'const LINUX: bool = intrinsic.comptime.is_linux();\n' +
    'const WASI: bool = intrinsic.comptime.is_wasi();\n' + main;
const nativeTarget = (bits, atomics) => target.replace(main,
    'const ATOMICS: bool = intrinsic.comptime.has_atomics();\n' +
    'const X64: bool = intrinsic.comptime.is_x86_64();\n' +
    'fn main() -> i32 { comptime if WIDTH == ' + bits + ' && LINUX && !WASI && ATOMICS == ' + atomics +
    ' && X64 == ' + atomics + ' { return 0; } else { return unexpected_target(); } }\n');
const staticEval = intrinsic + 'static N: i32 = intrinsic.comptime.eval(1);\nfn main() -> i32 { return N; }\n';
const nestedEval = intrinsic + 'fn main() -> i32 { return intrinsic.comptime.eval(intrinsic.comptime.eval(23)); }\n';
const halfMinF32 = 5n ** 150n;
const repeatFloat = (spelling) => 'static N: [f32; 150000] = [' + spelling + '; 150000];\n' + main;
const platformControl = (host, width) => intrinsic +
    'const HOST: bool = intrinsic.comptime.is_host();\nconst WIDTH: u8 = intrinsic.comptime.pointer_bits();\n' +
    'fn main() -> i32 { comptime if HOST == ' + host + ' && WIDTH == ' + width +
    ' { return 0; } else { return incorrect_target(); } }\n';
const bootCondition = (expr) => intrinsic + 'fn main() -> i32 { comptime if ' + expr + ' { return 0; } else { return missing(); } }\n';
const specializedEval = (parameters, typeArguments) => intrinsic +
    'fn pick<' + parameters + '>() -> i32 { comptime if intrinsic.comptime.eval(true) { return 23; } else { return 8; } }\n' +
    'fn main() -> i32 { return pick::<' + typeArguments + '>(); }\n';
const cases = [
    ['type-specialization-eval-condition', specializedEval('T', 'i32'), [], undefined, 23],
    ['value-specialization-eval-condition', specializedEval('comptime B: bool', 'comptime true'), [], undefined, 23],
    ['literal-specialization', 'fn pick<comptime B: bool>() -> i32 { return comptime if B { 1 } else { 2 }; }\n' +
        'fn main() -> i32 { return pick::<comptime true>() * 10 + pick::<comptime false>(); }\n', [], undefined, 12],
    ['eval-condition', bootCondition('intrinsic.comptime.eval(true)'), [], undefined, 0],
    ['eval-condition-short-or-type', bootCondition('intrinsic.comptime.eval(true || 1)')],
    ['eval-condition-short-or-name', bootCondition('intrinsic.comptime.eval(true || missing())')],
    ['eval-condition-unreached', bootCondition('true || intrinsic.comptime.eval(missing())'), [], undefined, 0],
    ['eval-condition-short-or-skips-division', bootCondition('intrinsic.comptime.eval(true || (1 / 0 == 0))'), [], undefined, 0],
    ['eval-condition-statement-false', intrinsic + 'fn main() -> i32 { comptime if intrinsic.comptime.eval(false) { return missing(); } else { return 23; } }\n', [], undefined, 23],
    ['nested-later', evalBody('i32', 'later()') + 'fn later() -> i32 { return intrinsic.comptime.eval(7 + 2); }\nfn main() -> i32 { return f(); }\n', [], undefined, 9],
    ['nested-earlier', intrinsic + 'fn later() -> i32 { return intrinsic.comptime.eval(7 + 2); }\n' +
        'fn f() -> i32 { return intrinsic.comptime.eval(later()); }\nfn main() -> i32 { return f(); }\n', [], undefined, 9],
    ['nested-eval-step-1', nestedEval, ['--comptime-steps', '1']],
    ['nested-eval-step-2', nestedEval, ['--comptime-steps', '2'], undefined, 23],
    ['static-eval-step-2', staticEval, ['--comptime-steps', '2']],
    ['static-eval-step-3', staticEval, ['--comptime-steps', '3'], undefined, 1],
    ['static-eval-memory-3199', staticEval, ['--comptime-memory', '3199']],
    ['static-eval-memory-3200', staticEval, ['--comptime-memory', '3200'], undefined, 1],
    ['static-float-positive-zero', repeatFloat('0.0')],
    ['static-float-constant-zero', 'const Z: f32 = 0.0;\n' + repeatFloat('Z'), ['--comptime-steps', '2']],
    ['static-float-negative-zero', repeatFloat('-0.0')],
    ['static-float-rounded-zero', repeatFloat('1_0e-100')],
    ['static-float-zero-tie', repeatFloat(String(halfMinF32) + 'e-150')],
    ['static-float-above-zero-tie', repeatFloat(String(halfMinF32 + 1n) + 'e-150')],
    ['static-float-repeat-step-1', repeatFloat('0.0'), ['--comptime-steps', '1']],
    ['static-float-repeat-step-2', repeatFloat('0.0'), ['--comptime-steps', '2']],
    ['static-repeat-cap', repeat(1000001, 0)],
    ['static-repeat-cap-control', repeat(1000000, 0)],
    ['static-step-1', stat, ['--comptime-steps', '1']],
    ['static-step-2', stat, ['--comptime-steps', '2'], undefined, 1],
    ...[1024, 2048, 2175, 2176].map((bytes) => ['static-memory-' + bytes, stat, ['--comptime-memory', String(bytes)]]),
    ...[0, 1].flatMap((value) => [3199, 3200, 4479, 4480].map((bytes) =>
        ['repeat-' + value + '-memory-' + bytes, repeat(10, value), ['--comptime-memory', String(bytes)]])),
    ['truncate', evalBody('i32', 'intrinsic.num.assert_exact(i32, intrinsic.num.truncate(u8, 273))') + 'fn main() -> i32 { return f(); }\n', [], undefined, 17],
    ['assert-exact', evalBody('i32', 'intrinsic.num.assert_exact(i32, 17)') + 'fn main() -> i32 { return f(); }\n', [], undefined, 17],
    ['assert-exact-overflow', evalBody('u8', 'intrinsic.num.assert_exact(u8, 256)') + main],
    ['wrapping-shl', evalBody('i32', 'intrinsic.num.wrapping_shl(3, 2)') + 'fn main() -> i32 { return f(); }\n', [], undefined, 12],
    ['wrapping-shl-negative-value', evalBody('i8', 'intrinsic.num.wrapping_shl(-1, 1)') +
        'fn main() -> i32 { return if f() == -2 { 17 } else { 1 }; }\n', [], undefined, 17],
    ['wrapping-shl-u128-overflow', evalBody('u128', 'intrinsic.num.wrapping_shl(170141183460469231731687303715884105728, 1)') +
        'fn main() -> i32 { return if f() == 0 { 17 } else { 1 }; }\n', [], undefined, 17],
    ['wrapping-shl-width', evalBody('i32', 'intrinsic.num.wrapping_shl(3, 33)') + main],
    ['wrapping-shl-negative', evalBody('i32', 'intrinsic.num.wrapping_shl(3, -1)') + main],
    ['wrapping-div', evalBody('i8', 'intrinsic.num.wrapping_div(-128, -1)') +
        'fn main() -> i32 { return if f() == -128 { 17 } else { 1 }; }\n', [], undefined, 17],
    ['wrapping-shl-truncate', evalBody('i8', 'intrinsic.num.wrapping_shl(64, 2)') +
        'fn main() -> i32 { return if f() == 0 { 17 } else { 1 }; }\n', [], undefined, 17],
    ['wrapping-runtime', intrinsic + 'fn shift(x: i8, n: u32) -> i8 { return intrinsic.num.wrapping_shl(x, n); }\n' +
        'fn div(x: i8, y: i8) -> i8 { return intrinsic.num.wrapping_div(x, y); }\n' +
        'fn main() -> i32 { return if shift(64, 2) == 0 && div(-128, -1) == -128 { 17 } else { 1 }; }\n', [], undefined, 17],
    ['wrapping-div-zero', evalBody('i32', 'intrinsic.num.wrapping_div(5, 0)') + main],
    ...['17 +1', '17 9', '+17', '0xz'].map((value, index) => ['input-positive-' + index, input(), inputs, value]),
    ['input-space', input(' X'), inputs, '17', 17],
    ['input-comments', input('/* name */ X').replace('intrinsic.comptime.input.', 'intrinsic /* root */ . comptime . /* family */ input . '), inputs, '17', 17],
    ['input-full-name', input('extra /* suffix */ . X'), inputs, '17'],
    ['input-arity', input().replace('X()', 'X(1)'), inputs, '17'],
    ['input-malformed-condition', bootCondition('intrinsic.comptime.input.X()'), inputs, '17x'],
    ['input-malformed-constant-condition', input().replace('= intrinsic.comptime.input.X()',
        '= comptime if intrinsic.comptime.input.X() { 1 } else { 0 }'), inputs, '17x'],
    ['input-malformed-eval', evalBody('i32', 'intrinsic.comptime.input.X()') + main, inputs, '17 +1'],
    ['input-over-cap', input(), inputs, '1'.repeat(4097)],
    ['input-at-cap', input(), inputs, ' '.repeat(4094) + '17', 17],
    ['input-duplicate', input(), [...inputs, ...inputs], '17'],
    ['input-duplicate-missing', input(), [...inputs, '--comptime-input', 'X=missing.txt'], '17'],
    ['input-invalid-name-missing', input(), ['--comptime-input', '9=missing.txt'], '17'],
    ['input-missing', input(), ['--comptime-input', 'X=missing.txt'], '17'],
    ['input-missing-source-priority', null, ['--comptime-input', 'X=missing.txt'], '17'],
    ['grouped-minus', 'const X: i8 = -((129));\n' + main],
    ['tilde-left', 'const X: Text = "text";\nconst Y: bool = ~X == 0;\n' + main],
    ['tilde-right', 'const X: Text = "text";\nconst Y: bool = 0 == ~X;\n' + main],
    ['platform-last-host', platformControl(true, 16), ['--platform', 'wasm32-freestanding', '--platform', 'host', '--target-pointer-bits', '16']],
    ['platform-last-wasm', platformControl(false, 32), ['--platform', 'host', '--platform', 'wasm32-freestanding']],
    ['platform-last-host-with-native', nativeTarget(64, true), ['--platform', 'wasm32-freestanding', '--native-target', 'x86_64-linux', '--platform', 'host']],
    ['host-native', nativeTarget(64, true), ['--platform', 'host', '--native-target', 'x86_64-linux']],
    ['native-host', nativeTarget(64, true), ['--native-target', 'x86_64-linux', '--platform', 'host']],
    ['wasm-native-conflict', target, ['--platform', 'wasm32-freestanding', '--native-target', 'x86_64-linux']],
    ['native-wasm-conflict', target, ['--native-target', 'x86_64-linux', '--platform', 'wasm32-freestanding']],
    ['riscv', nativeTarget(64, false), ['--native-target', 'riscv64-linux']],
    ['riscv-width-override', nativeTarget(32, false), ['--native-target', 'riscv64-linux', '--target-pointer-bits', '32']],
    ['wasi-loose', target, ['--platform', 'wasi']],
    ['wasi-canonical', target, ['--platform', 'wasm32-wasip3']],
    ['native-fixed-width', target, ['--native-target', 'x86_64-linux', '--target-pointer-bits', '32']],
    ['wasm-fixed-width', target, ['--target-pointer-bits', '64', '--platform', 'wasm32-freestanding']],
    ['array-width', 'static N: [u8; 65536] = [0; 65536];\n' + main, ['--platform', 'host', '--target-pointer-bits', '16']],
    ['array-width-control', 'static N: [u8; 65535] = [0; 65535];\n' + main, ['--platform', 'host', '--target-pointer-bits', '16']],
    ['unknown-active-function', bootCondition('true').replace('return 0;', 'return missing();').replace('else { return missing(); }', 'else { return 0; }')],
    ['unknown-pruned-function', bootCondition('true'), [], undefined, 0],
    ['invalid-condition-order', bootCondition('intrinsic.comptime.eval(missing())')],
    ['two-unknown-active-functions', intrinsic + 'fn first() -> i32 { return missing_a(); }\n' +
        'fn second() -> i32 { return missing_b(); }\n' + main],
];

function run(dir, label, binary, args) {
    const result = spawnSync(binary, args, { cwd: dir, timeout: 120_000, maxBuffer: 4 * 1024 * 1024 });
    if (result.error) throw result.error;
    const { status, signal, stdout, stderr } = result;
    writeFileSync(resolve(dir, label + '.stdout'), stdout);
    writeFileSync(resolve(dir, label + '.stderr'), stderr);
    writeFileSync(resolve(dir, label + '.json'), JSON.stringify({ binary, args, status, signal }) + '\n');
    return { status, stdout: stdout.toString(), stderr: stderr.toString() };
}

function diagnostics(text) {
    return text.trim().split(/\r?\n/).filter(Boolean).flatMap((line) => {
        if (!line.trimStart().startsWith('{')) return [{ unstructured: line }];
        const { diagnostics: items } = JSON.parse(line);
        if (!Array.isArray(items)) throw new Error('missing structured diagnostics');
        return items;
    });
}

function cliError(item) {
    return item?.code === 'E9000' && item.severity === 'error' && item.primary === null &&
        isDeepStrictEqual(item.related, []) && isDeepStrictEqual(item.notes, []) && isDeepStrictEqual(item.suggestions, []);
}

const msvcSourceChatter = new Set([
    'zeo_entry.c', 'payload_path.c', 'windows_path.c', 'float.c', 'd2s.c', 'f2s.c',
    'console.c', 'process.c', 'random.c', 'file.c', 'file_stream.c', 'filesystem.c',
    'testing.c', 'reactor.c', 'unix.c',
]);

function buildDiagnostics(stderr, msvc = process.platform === 'win32') {
    const chatter = (line) => msvc && (msvcSourceChatter.has(line) || /^(?:zeo_unit_\d+\.c|\d+\.i)$/.test(line));
    return diagnostics(stderr.split(/\r?\n/u).filter((line) => !chatter(line)).join('\n'));
}

const syntheticWarning = 'zeo_entry.c(7): warning C4101: unreferenced local variable';
const warningControl = buildDiagnostics('zeo_entry.c\r\n0.i\r\nzeo_unit_0.c\r\n' + syntheticWarning + '\r\n', true);
if (!isDeepStrictEqual(warningControl, [{ unstructured: syntheticWarning }])) {
    throw new Error('successful build stderr filter must retain an MSVC warning');
}
writeFileSync(resolve(out, 'build-stderr-control.json'), JSON.stringify(warningControl) + '\n');

const exceptions = {
    'input-duplicate-missing': /^comptime input X: /,
    'input-missing': /^comptime input X: /,
    'input-missing-source-priority': /^comptime input X: /,
    'wasi-canonical': /^WASI components require a manifest target with a pinned WIT world$/,
};

const folds = {
    'nested-eval-step-2': ['eval:i32:23'],
    'static-eval-step-3': ['static:i32:1'],
    'static-eval-memory-3200': ['static:i32:1'],
    'static-float-constant-zero': ['constant:f32:0.0'],
    'wrapping-shl-negative-value': ['eval:i8:-2'],
    'wrapping-shl-u128-overflow': ['eval:u128:0'],
    'platform-last-host': ['constant:bool:true', 'constant:u8:16'],
    'platform-last-wasm': ['constant:bool:false', 'constant:u8:32'],
    'platform-last-host-with-native': ['constant:u8:64', 'constant:bool:true', 'constant:bool:false', 'constant:bool:true', 'constant:bool:true'],
    'nested-later': ['eval:i32:9', 'eval:i32:9'],
    'nested-earlier': ['eval:i32:9', 'eval:i32:9'],
    'static-step-2': ['static:i32:1'],
    'static-memory-2176': ['static:i32:1'],
    truncate: ['eval:i32:17'],
    'assert-exact': ['eval:i32:17'],
    'wrapping-shl': ['eval:i32:12'],
    'wrapping-shl-truncate': ['eval:i8:0'],
    'wrapping-div': ['eval:i8:-128'],
    'input-space': ['constant:i32:17'],
    'input-comments': ['constant:i32:17'],
    'input-at-cap': ['constant:i32:17'],
    'host-native': ['constant:u8:64', 'constant:bool:true', 'constant:bool:false', 'constant:bool:true', 'constant:bool:true'],
    'native-host': ['constant:u8:64', 'constant:bool:true', 'constant:bool:false', 'constant:bool:true', 'constant:bool:true'],
    riscv: ['constant:u8:64', 'constant:bool:true', 'constant:bool:false', 'constant:bool:false', 'constant:bool:false'],
    'riscv-width-override': ['constant:u8:32', 'constant:bool:true', 'constant:bool:false', 'constant:bool:false', 'constant:bool:false'],
    'wasi-canonical': ['constant:u8:32', 'constant:bool:false', 'constant:bool:true'],
};

const packageEmissionCases = new Set(['type-specialization-eval-condition', 'value-specialization-eval-condition']);
const nativeDriverCases = new Set([
    ...packageEmissionCases,
    'literal-specialization', 'eval-condition', 'eval-condition-statement-false', 'wrapping-runtime', 'unknown-pruned-function',
]);
const failures = [];
const rows = [];
for (const [name, source, flags = [], contents, exit] of cases) {
    const dir = resolve(out, name);
    mkdirSync(dir);
    const file = source === null ? 'absent.zeo' : 'probe.zeo';
    if (source !== null) writeFileSync(resolve(dir, file), source);
    if (contents !== undefined) writeFileSync(resolve(dir, 'flag.txt'), contents);
    const common = [file, ...flags];
    const seedOutput = 'seed-native' + suffix;
    const configuredBuild = flags.some((flag) => flag.startsWith('--comptime-'));
    const seedOptions = ['--linker', 'system', '-o', seedOutput, '--diagnostic-format=json'];
    const left = configuredBuild
        ? run(dir, 'seed', seed, ['build', ...common, ...seedOptions])
        : run(dir, 'seed', seed, ['check', ...common, '--diagnostic-format=json']);
    const right = run(dir, 'driver', driver, ['types', file, '--folds', ...flags, '--diagnostic-format=json']);
    const row = {
        name, seed: left.status, driver: right.status,
        seedDiagnostics: configuredBuild && left.status === 0 ? buildDiagnostics(left.stderr) : diagnostics(left.stderr),
        driverDiagnostics: diagnostics(right.stderr),
        folds: right.stdout.trim().split(/\r?\n/).filter(Boolean),
    };
    if ((left.status === 0 && row.seedDiagnostics.length) || (right.status === 0 && row.driverDiagnostics.length)) {
        failures.push(name + ': unexpected successful-command diagnostics');
    }
    if (exit !== undefined) {
        const build = configuredBuild || left.status !== 0 ? left
            : run(dir, 'seed-build', seed, ['build', ...common, ...seedOptions]);
        if (build !== left && build.status === 0 && buildDiagnostics(build.stderr).length) {
            failures.push(name + ': unexpected seed build diagnostics');
        }
        row.seedNative = build.status === 0 ? run(dir, 'seed-exec', resolve(dir, seedOutput), []).status : null;
        if (row.seedNative !== exit) failures.push(name + ': seed executable exit status');
        if (nativeDriverCases.has(name)) {
            const output = 'driver-native' + suffix;
            const module = resolve(dir, 'src/driver');
            mkdirSync(module, { recursive: true });
            for (const name of ['package.toml', 'package.lock']) copyFileSync(resolve('compiler', name), resolve(dir, name));
            cpSync(resolve('compiler/src/native'), resolve(dir, 'src/native'), { recursive: true });
            writeFileSync(resolve(module, 'main.zeo'), source.replaceAll('intrinsic', 'core'));
            if (packageEmissionCases.has(name)) {
                const locked = ['--target', 'zeo-dev', '--locked', '--package-cache', cache, '--diagnostic-format=json'];
                mkdirSync(resolve(dir, 'driver-c'));
                const seedC = run(dir, 'seed-emit-c', seed, ['emit-c', 'package.toml', '-o', 'seed-c', ...locked]);
                const driverC = run(dir, 'driver-emit-c', driver, ['emit-c', 'package.toml', 'driver-c', ...locked]);
                row.seedEmit = seedC.status;
                row.driverEmit = driverC.status;
                for (const [label, emission] of [['seed', seedC], ['driver', driverC]]) {
                    if (emission.status !== 0 || diagnostics(emission.stderr).length ||
                        !readdirSync(resolve(dir, label + '-c')).some((file) => file.endsWith('.c'))) {
                        failures.push(name + ': failed ' + label + ' package C emission');
                    }
                }
            }
            const native = run(dir, 'driver-build', driver,
                ['build', 'package.toml', '--target', 'zeo-dev', '--locked', '--package-cache', cache,
                    '--runtime-root', runtime, '--linker', 'system', '-o', output, '--diagnostic-format=json']);
            if (native.status === 0 && buildDiagnostics(native.stderr).length) {
                failures.push(name + ': unexpected development build diagnostics');
            }
            row.driverNative = native.status === 0 ? run(dir, 'driver-exec', resolve(dir, output), []).status : null;
            if (row.driverNative !== exit) failures.push(name + ': development executable exit status');
        }
    }
    if (exceptions[name]) {
        const expectedDriver = name === 'wasi-canonical' ? 0 : 1;
        const expectedDiagnostic = name === 'input-missing-source-priority' ? 'absent.zeo: source file not found'
            : 'could not read declared comptime input';
        row.documentedException = true;
        if (left.status !== 1 || right.status !== expectedDriver || row.seedDiagnostics.length !== 1
            || !cliError(row.seedDiagnostics[0]) || !exceptions[name].test(row.seedDiagnostics[0].message)
            || (expectedDriver === 1 && (row.driverDiagnostics.length !== 1 || !cliError(row.driverDiagnostics[0])
                || row.driverDiagnostics[0].message !== expectedDiagnostic))) {
            failures.push(name + ': changed documented exception');
        }
    } else if (left.status !== right.status || !isDeepStrictEqual(row.seedDiagnostics, row.driverDiagnostics)) {
        failures.push(name + ': status or ordered diagnostics');
    }
    const observed = row.folds.map((line) => {
        const [kind, byte, type, value, ...extras] = line.split('\t');
        if (!/^\d+$/.test(byte) || !source || Number(byte) >= Buffer.byteLength(source) || extras.length) {
            failures.push(name + ': invalid fold record');
        }
        return [kind, type, value].join(':');
    });
    if (!isDeepStrictEqual(observed.sort(), (folds[name] ?? []).slice().sort())) {
        failures.push(name + ': folded values');
    }
    rows.push(row);
}
const report = { seedDigest, driverDigest: digest(driver), cases: rows, failures };
writeFileSync(resolve(out, 'report.json'), JSON.stringify(report, null, 2) + '\n');
console.log(JSON.stringify({ cases: rows.length, exceptions: rows.filter((row) => row.documentedException).length, failures }));
if (failures.length) process.exitCode = 1;
