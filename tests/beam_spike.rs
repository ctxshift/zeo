mod common;

use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn erlc_available() -> bool {
    Command::new("erlc")
        .arg("-help")
        .output()
        .is_ok_and(|out| out.status.success())
}

#[test]
fn beam_spike_package_tests_and_erlc_end_to_end() {
    let root = repo_root();
    let manifest = root
        .join("examples")
        .join("beam_spike")
        .join("package.toml");

    let zeo_test = common::zeo_bin()
        .arg("test")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        zeo_test.status.success(),
        "zeo test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&zeo_test.stdout),
        String::from_utf8_lossy(&zeo_test.stderr)
    );
    let test_stdout = String::from_utf8_lossy(&zeo_test.stdout);
    assert!(test_stdout.contains("8 passed; 0 failed"), "{test_stdout}");

    if !erlc_available() {
        return;
    }

    let tmp = common::next_temp_dir("zeo-beam-spike");
    let fixtures_dir = root.join("examples").join("beam_spike").join("fixtures");
    let compile = Command::new("erlc")
        .arg("-o")
        .arg(&tmp)
        .arg(fixtures_dir.join("hello.erl"))
        .arg(fixtures_dir.join("fib.erl"))
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "erlc failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let hello_run = common::zeo_bin()
        .arg("run")
        .arg(&manifest)
        .arg("--")
        .arg(tmp.join("hello.beam"))
        .arg("answer")
        .output()
        .unwrap();
    assert!(
        hello_run.status.success(),
        "hello:answer/0 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&hello_run.stdout),
        String::from_utf8_lossy(&hello_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&hello_run.stdout).trim(), "42");

    let fib_run = common::zeo_bin()
        .arg("run")
        .arg(&manifest)
        .arg("--")
        .arg(tmp.join("fib.beam"))
        .arg("fib")
        .arg("20")
        .output()
        .unwrap();
    assert!(
        fib_run.status.success(),
        "fib:fib(20) failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&fib_run.stdout),
        String::from_utf8_lossy(&fib_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&fib_run.stdout).trim(), "6765");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn beam_spike_vm_emits_c_for_wasm32_freestanding() {
    let root = repo_root();
    let vm_src = root
        .join("examples")
        .join("beam_spike")
        .join("src")
        .join("vm")
        .join("mod.zeo");
    let tmp = common::next_temp_dir("zeo-beam-spike-wasm32");
    let out_c = tmp.join("vm_wasm32.c");

    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&vm_src)
        .arg("-o")
        .arg(&out_c)
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ])
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "emit-c failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&emit.stdout),
        String::from_utf8_lossy(&emit.stderr)
    );

    let emitted = std::fs::read_to_string(&out_c).unwrap();
    assert!(
        emitted.contains("ZEO_EXPORT int32_t beam_vm_run("),
        "{emitted}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn beam_spike_vm_builds_and_runs_freestanding_wasm32_and_wasm64() {
    let root = repo_root();
    let vm_src = root
        .join("examples")
        .join("beam_spike")
        .join("src")
        .join("vm")
        .join("mod.zeo");
    let tmp = common::next_temp_dir("zeo-beam-spike-wasm-exec");
    let wasm32_out = tmp.join("beam_vm_wasm32.wasm");
    let wasm64_out = tmp.join("beam_vm_wasm64.wasm");

    for (platform, out) in [
        ("wasm32-freestanding", &wasm32_out),
        ("wasm64-freestanding", &wasm64_out),
    ] {
        let built = common::zeo_bin()
            .args([
                "build",
                vm_src.to_str().unwrap(),
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "--profile",
                "shipping",
                "-o",
                out.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        if !built.status.success() {
            let stderr = String::from_utf8_lossy(&built.stderr);
            if stderr.contains("WASI toolchain is missing")
                || stderr.contains("differs from the recorded installation")
            {
                let _ = std::fs::remove_dir_all(&tmp);
                return;
            }
            panic!(
                "zeo build for {platform} failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&built.stdout),
                stderr
            );
        }
        assert!(out.is_file(), "missing {}", out.display());
    }

    let node_check = std::process::Command::new("node").arg("--version").output();
    let Ok(node_ver) = node_check else {
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    };
    if !node_ver.status.success() {
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }

    let runner = tmp.join("run_wasm.mjs");
    std::fs::write(
        &runner,
        r#"import fs from 'node:fs';
import assert from 'node:assert/strict';

const opNone = () => ({ tag: 0, value: 0n });
const opU = (v) => ({ tag: 0, value: BigInt(v) });
const opI = (v) => ({ tag: 1, value: BigInt(v) });
const opX = (r) => ({ tag: 3, value: BigInt(r) });
const opLabel = (l) => ({ tag: 5, value: BigInt(l) });

function makeInstr(opcode, ops = []) {
  const full = [...ops];
  while (full.length < 6) full.push(opNone());
  return { opcode, arity: ops.length, ops: full };
}

function makeSmallInt(val) {
  return (BigInt(val) << 4n) | 3n;
}

function asSmallInt(term) {
  return Number(BigInt.asIntN(64, term) >> 4n);
}

async function runTest(wasmPath, is64) {
  const bytes = fs.readFileSync(wasmPath);
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const { memory, beam_vm_run } = instance.exports;
  const base = memory.buffer.byteLength;
  memory.grow(is64 ? 2n : 2);
  const view = () => new DataView(memory.buffer);
  const ptrSize = is64 ? 8 : 4;
  const writePtr = (off, addr) => {
    if (is64) view().setBigUint64(off, BigInt(addr), true);
    else view().setUint32(off, Number(addr), true);
  };
  const readPtr = (off) => (is64 ? view().getBigUint64(off, true) : BigInt(view().getUint32(off, true)));

  let cursor = base + 64;
  const alloc = (size, align = 8) => {
    cursor = (cursor + align - 1) & ~(align - 1);
    const addr = cursor;
    cursor += size;
    return addr;
  };

  function runProgram(instrs, labels, imports, initX, redsPerSlice) {
    cursor = base + 64;
    const xregsAddr = alloc(16 * ptrSize, ptrSize);
    for (let i = 0; i < 16; i++) writePtr(xregsAddr + i * ptrSize, makeSmallInt(initX[i] ?? 0));
    const stackAddr = alloc(64 * ptrSize, ptrSize);
    const cpStackAddr = alloc(64 * ptrSize, ptrSize);
    const labelAddr = alloc(labels.length * ptrSize, ptrSize);
    for (let i = 0; i < labels.length; i++) writePtr(labelAddr + i * ptrSize, labels[i]);
    const dv = view();
    const importAddr = alloc(imports.length * 12, 4);
    for (let i = 0; i < imports.length; i++) {
      const off = importAddr + i * 12;
      dv.setUint32(off + 0, imports[i].mod, true);
      dv.setUint32(off + 4, imports[i].func, true);
      dv.setUint32(off + 8, imports[i].arity, true);
    }
    const instrAddr = alloc(instrs.length * 104, 8);
    for (let i = 0; i < instrs.length; i++) {
      const off = instrAddr + i * 104;
      dv.setUint8(off + 0, instrs[i].opcode);
      dv.setUint8(off + 1, instrs[i].arity);
      for (let j = 0; j < 6; j++) {
        const opOff = off + 8 + j * 16;
        dv.setUint8(opOff + 0, instrs[i].ops[j].tag);
        dv.setBigInt64(opOff + 8, instrs[i].ops[j].value, true);
      }
    }
    const vmAddr = alloc(is64 ? 160 : 104, 8);
    const redsOffset = is64 ? 144 : 88;
    const totalRedsOffset = is64 ? 152 : 96;
    const haltedOffset = is64 ? 48 : 24;
    const errOffset = is64 ? 52 : 28;
    const resultOffset = is64 ? 56 : 32;
    if (!is64) {
      dv.setUint32(vmAddr + 0, xregsAddr, true);
      dv.setUint32(vmAddr + 4, stackAddr, true);
      dv.setUint32(vmAddr + 8, 0, true);
      dv.setUint32(vmAddr + 12, cpStackAddr, true);
      dv.setUint32(vmAddr + 16, 0, true);
      dv.setUint32(vmAddr + 20, 0, true);
      dv.setInt32(vmAddr + 24, 0, true);
      dv.setInt32(vmAddr + 28, 0, true);
      dv.setUint32(vmAddr + 32, 11, true);
      dv.setUint32(vmAddr + 36, instrAddr, true);
      dv.setUint32(vmAddr + 40, instrs.length, true);
      dv.setUint32(vmAddr + 44, labelAddr, true);
      dv.setUint32(vmAddr + 48, labels.length, true);
      dv.setUint32(vmAddr + 52, importAddr, true);
      dv.setUint32(vmAddr + 56, imports.length, true);
      dv.setUint32(vmAddr + 60, 10, true);
      dv.setUint32(vmAddr + 64, 11, true);
      dv.setUint32(vmAddr + 68, 12, true);
      dv.setUint32(vmAddr + 72, 13, true);
      dv.setUint32(vmAddr + 76, 14, true);
      dv.setBigUint64(vmAddr + 80, 0n, true);
      dv.setBigInt64(vmAddr + 88, BigInt(redsPerSlice), true);
      dv.setBigUint64(vmAddr + 96, 0n, true);
    } else {
      dv.setBigUint64(vmAddr + 0, BigInt(xregsAddr), true);
      dv.setBigUint64(vmAddr + 8, BigInt(stackAddr), true);
      dv.setBigUint64(vmAddr + 16, 0n, true);
      dv.setBigUint64(vmAddr + 24, BigInt(cpStackAddr), true);
      dv.setBigUint64(vmAddr + 32, 0n, true);
      dv.setBigUint64(vmAddr + 40, 0n, true);
      dv.setInt32(vmAddr + 48, 0, true);
      dv.setInt32(vmAddr + 52, 0, true);
      dv.setBigUint64(vmAddr + 56, 11n, true);
      dv.setBigUint64(vmAddr + 64, BigInt(instrAddr), true);
      dv.setBigUint64(vmAddr + 72, BigInt(instrs.length), true);
      dv.setBigUint64(vmAddr + 80, BigInt(labelAddr), true);
      dv.setBigUint64(vmAddr + 88, BigInt(labels.length), true);
      dv.setBigUint64(vmAddr + 96, BigInt(importAddr), true);
      dv.setBigUint64(vmAddr + 104, BigInt(imports.length), true);
      dv.setUint32(vmAddr + 112, 10, true);
      dv.setUint32(vmAddr + 116, 11, true);
      dv.setUint32(vmAddr + 120, 12, true);
      dv.setUint32(vmAddr + 124, 13, true);
      dv.setUint32(vmAddr + 128, 14, true);
      dv.setBigUint64(vmAddr + 136, 0n, true);
      dv.setBigInt64(vmAddr + 144, BigInt(redsPerSlice), true);
      dv.setBigUint64(vmAddr + 152, 0n, true);
    }
    const arg = is64 ? BigInt(vmAddr) : vmAddr;
    let yields = 0;
    let rc = beam_vm_run(arg);
    while (rc === 1) {
      yields++;
      view().setBigInt64(vmAddr + redsOffset, BigInt(redsPerSlice), true);
      rc = beam_vm_run(arg);
    }
    const out = view();
    return {
      rc,
      yields,
      halted: out.getInt32(vmAddr + haltedOffset, true),
      err: out.getInt32(vmAddr + errOffset, true),
      result: asSmallInt(readPtr(vmAddr + resultOffset)),
      totalReds: Number(out.getBigUint64(vmAddr + totalRedsOffset, true)),
    };
  }

  const mulRes = runProgram(
    [makeInstr(11, [opLabel(0), opU(0), opI(6), opI(7), opX(0)]), makeInstr(19, [])],
    [0],
    [{ mod: 1, func: 12, arity: 2 }],
    [],
    4000,
  );
  assert.equal(mulRes.rc, 0);
  assert.equal(mulRes.halted, 1);
  assert.equal(mulRes.err, 0);
  assert.equal(mulRes.result, 42);

  const fibRes = runProgram(
    [
      makeInstr(1, [opU(1)]),
      makeInstr(39, [opLabel(2), opX(0), opI(1)]),
      makeInstr(64, [opX(1), opX(0)]),
      makeInstr(19, []),
      makeInstr(1, [opU(2)]),
      makeInstr(11, [opLabel(0), opU(0), opX(1), opX(2), opX(3)]),
      makeInstr(64, [opX(2), opX(1)]),
      makeInstr(64, [opX(3), opX(2)]),
      makeInstr(11, [opLabel(1), opU(1), opX(0), opI(1), opX(0)]),
      makeInstr(6, [opU(3), opLabel(1)]),
    ],
    [0, 0, 4],
    [{ mod: 1, func: 10, arity: 2 }, { mod: 1, func: 11, arity: 2 }],
    [20, 0, 1],
    5,
  );
  assert.equal(fibRes.rc, 0);
  assert.equal(fibRes.halted, 1);
  assert.equal(fibRes.err, 0);
  assert.equal(fibRes.result, 6765);
  assert.equal(fibRes.yields, 4);
  assert.equal(fibRes.totalReds, 20);
}

await runTest(process.argv[2], false);
await runTest(process.argv[3], true);
"#,
    )
    .unwrap();

    let run = std::process::Command::new("node")
        .arg(&runner)
        .arg(&wasm32_out)
        .arg(&wasm64_out)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "node wasm execution failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
