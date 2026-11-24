"""Mixed C++/float multi-module game-loop benchmark and correctness oracle."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import struct
import subprocess
import time

import report_paths


def f32(value):
    return struct.unpack("<f", struct.pack("<f", float(value)))[0]


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def command(args, log, timeout=180):
    start = time.perf_counter()
    with log.with_suffix(".out").open("wb") as out, log.with_suffix(".err").open("wb") as err:
        process = subprocess.Popen(
            args,
            stdout=out,
            stderr=err,
            start_new_session=os.name != "nt",
        )
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            if os.name == "nt":
                subprocess.run(
                    ["taskkill", "/PID", str(process.pid), "/T", "/F"],
                    capture_output=True,
                    check=False,
                )
            else:
                import signal
                os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            raise TimeoutError(f"timed out: {args}")
    stdout = log.with_suffix(".out").read_text(errors="replace")
    stderr = log.with_suffix(".err").read_text(errors="replace")
    record = {
        "command": list(map(str, args)),
        "seconds": time.perf_counter() - start,
        "exit": process.returncode,
        "stdout": stdout,
        "stderr": stderr[-4000:],
    }
    for line in stderr.splitlines():
        if line.startswith('{"'):
            try:
                value = json.loads(line)
            except json.JSONDecodeError:
                continue
            if value.get("kind") == "zeo.timings.v1":
                record["timings"] = value
    return record


VENDOR_C = r"""#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif
#include <stdint.h>
#include <stdio.h>
#if defined(_WIN32)
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
double vendor_now_seconds(void) {
    LARGE_INTEGER freq, now;
    QueryPerformanceFrequency(&freq);
    QueryPerformanceCounter(&now);
    return (double)now.QuadPart / (double)freq.QuadPart;
}
#else
#include <time.h>
double vendor_now_seconds(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
}
#endif

float vendor_terrain_height(float x, float z) {
    float sx = x * 0.0625f;
    float sz = z * 0.0625f;
    float wx = sx - (float)(int32_t)sx;
    float wz = sz - (float)(int32_t)sz;
    return 0.25f * (wx * wx) + 0.125f * (wz * wz) - 0.125f;
}

void vendor_report(double runtime_seconds, double energy, int32_t events, int32_t steps, int32_t allocs) {
    printf("{\"runtime_seconds\":%.9f,\"energy\":%.9g,\"events\":%d,\"steps\":%d,\"allocs\":%d}\n",
           runtime_seconds, energy, events, steps, allocs);
    fflush(stdout);
}
"""

PHYSICS_HPP = r"""#pragma once
namespace engine {
struct Broadphase {
    float gravity;
    float drag;
    int steps;
    Broadphase(float g, float d) noexcept;
    ~Broadphase() noexcept;
    float impulse(float px, float py, float pz, float vx, float vy, float vz, float dt) noexcept;
    int step_count() const noexcept;
};
inline float damp_velocity(float v, float drag, float dt) noexcept {
    return v * (1.0f - drag * dt);
}
int allocation_count() noexcept;
}
"""

PHYSICS_CPP = r"""#include "physics.hpp"
#include <cstdlib>
#include <new>

static int g_allocations = 0;

void* operator new(std::size_t size) {
    ++g_allocations;
    if (void* ptr = std::malloc(size)) {
        return ptr;
    }
    throw std::bad_alloc();
}

void operator delete(void* ptr) noexcept {
    std::free(ptr);
}

void operator delete(void* ptr, std::size_t) noexcept {
    std::free(ptr);
}

namespace engine {
Broadphase::Broadphase(float g, float d) noexcept : gravity(g), drag(d), steps(0) {}
Broadphase::~Broadphase() noexcept {}

float Broadphase::impulse(float px, float py, float pz, float vx, float vy, float vz, float dt) noexcept {
    steps += 1;
    float force = gravity * (1.0f - drag * dt);
    float state = (px * 0.125f + pz * 0.125f) - (py * 0.0625f);
    float speed = (vx * 0.5f + vy * 0.25f + vz * 0.5f) * 0.125f;
    for (int k = 0; k < 4; ++k) {
        state = state * 0.75f + speed * 0.25f + 0.03125f;
        speed = speed * 0.875f - state * 0.125f;
    }
    return force + (state - speed) * 0.25f;
}

int Broadphase::step_count() const noexcept {
    return steps;
}

int allocation_count() noexcept {
    return g_allocations;
}
}
"""


def build_vendor_lib(work_dir):
    build_dir = work_dir / "vendor_lib_build"
    build_dir.mkdir(parents=True, exist_ok=True)
    src = build_dir / "vendor_math.c"
    src.write_text(VENDOR_C, encoding="utf-8", newline="\n")
    commands = []
    if os.name == "nt":
        obj = build_dir / "vendor_math.obj"
        lib = build_dir / "vendor_math.lib"
        cc = os.environ.get("CC", "cl")
        res1 = command([cc, "/nologo", "/std:c11", "/O2", "/c", str(src), f"/Fo{obj}"], build_dir / "cc")
        commands.append(res1)
        if res1["exit"] != 0:
            raise RuntimeError(f"vendor_math.c compile failed: {res1['stderr']}")
        res2 = command(["lib", "/nologo", f"/OUT:{lib}", str(obj)], build_dir / "lib")
        commands.append(res2)
        if res2["exit"] != 0:
            raise RuntimeError(f"vendor_math.lib archive failed: {res2['stderr']}")
        rel_asset = "src/native/windows/vendor_math.lib"
        section = '[native-assets.windows-x64]\nlink-inputs = ["src/native/windows/vendor_math.lib"]'
    else:
        obj = build_dir / "vendor_math.o"
        lib = build_dir / "libvendor_math.a"
        cc = os.environ.get("CC", "cc")
        res1 = command([cc, "-std=c11", "-O2", "-c", str(src), "-o", str(obj)], build_dir / "cc")
        commands.append(res1)
        if res1["exit"] != 0:
            raise RuntimeError(f"vendor_math.c compile failed: {res1['stderr']}")
        res2 = command(["ar", "rcs", str(lib), str(obj)], build_dir / "ar")
        commands.append(res2)
        if res2["exit"] != 0:
            raise RuntimeError(f"libvendor_math.a archive failed: {res2['stderr']}")
        rel_asset = "src/native/linux/libvendor_math.a"
        section = '[native-assets.linux-x64]\nlink-inputs = ["src/native/linux/libvendor_math.a"]'
    return {
        "path": lib,
        "rel_asset": rel_asset,
        "manifest_section": section,
        "sha256": sha256(lib),
        "source_sha256": sha256(src),
        "commands": commands,
    }


def write_text(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def subsystem_source(index, signature_extra=False, private_alt=False):
    sig_param = ", extra_drag: f32" if signature_extra else ""
    drag_expr = "1.0 - (0.02 + extra_drag) * dt" if signature_extra else "bridge.damp(1.0, 0.02, dt)"
    bias_expr = (
        "(0.0005 + 0.0005) + 0.0001 * k" if private_alt else "0.001 + 0.0001 * k"
    )
    bias_arg = str((index % 7) + 1)
    return f"""use math;
use ecs;
use bridge;
use intrinsic;

private fn tuning_bias(index: i32) -> f32 {{
    const k = intrinsic.num.value_or(intrinsic.num.round(f32, index % 8, intrinsic.num.nearest_even), 0.0);
    return {bias_expr};
}}

pub fn step_subsystem(
    slot: &mut ecs.Slot<ecs.RigidBody>,
    dt: f32,
    impulse: f32,
    index: i32{sig_param},
) -> i32 {{
    const bias = tuning_bias(index + {bias_arg});
    const px = (*slot).pos.x;
    const pz = (*slot).pos.z;
    const floor_y = bridge.terrain_height(px, pz) + bias;
    const drag_factor = {drag_expr};
    const accel_y = -8.0 + impulse * 0.25;
    return ecs.step_body::<ecs.RigidBody>(slot, accel_y, drag_factor, dt, floor_y);
}}
"""


def main_source(modules, entities, frames, sig_extra_sim0=False):
    step_count = max(modules, entities)
    uses = "".join(f"use sim{m};\n" for m in range(modules))
    calls = []
    for step in range(step_count):
        m = step % modules
        e = step % entities
        extra_arg = ", 0.0" if (sig_extra_sim0 and m == 0) else ""
        calls.append(
            f"                    const s{step} = slots[{e}];\n"
            f"                    const imp{step} = physics.Broadphase_impulse("
            f"&mut bp, s{step}.pos.x, s{step}.pos.y, s{step}.pos.z, "
            f"s{step}.vel.x, s{step}.vel.y, s{step}.vel.z, dt);\n"
            f"                    events = events + sim{m}.step_subsystem("
            f"&mut slots[{e}], dt, imp{step}, {step}{extra_arg});"
        )
    calls_block = "\n".join(calls)
    return f"""use math;
use ecs;
use bridge;
use intrinsic;
{uses}
cpp import physics from "physics.hpp" {{ engine::Broadphase as Broadphase; }}

fn make_slot(index: i32) -> ecs.Slot<ecs.RigidBody> {{
    const fi = intrinsic.num.value_or(intrinsic.num.round(f32, index, intrinsic.num.nearest_even), 0.0);
    const lane = intrinsic.num.value_or(intrinsic.num.round(f32, index % 8, intrinsic.num.nearest_even), 0.0);
    return ecs.Slot::<ecs.RigidBody> {{
        pos: math.Vec3 {{ x: (lane - 3.5) * 0.5, y: 1.5 + lane * 0.25, z: (fi * 0.125) - 2.0 }},
        vel: math.Vec3 {{ x: 0.75 + lane * 0.125, y: 0.25, z: -0.5 + lane * 0.0625 }},
        meta: ecs.RigidBody {{ inv_mass_val: 0.875 + lane * 0.03125, bounce: 0.75 }},
    }};
}}

fn main() -> i32 {{
    unsafe {{
        match physics.Broadphase(-8.0, 0.03125) {{
            Result.Err(_) => {{ return 1; }}
            Result.Ok(owner) => {{
                var bp = move owner;
                defer physics.destroy(move bp);
                var slots: [ecs.Slot<ecs.RigidBody>; {entities}] = [make_slot(0); {entities}];
                var init_idx: usize = 0;
                var init_i32: i32 = 0;
                while init_idx < {entities} {{
                    slots[init_idx] = make_slot(init_i32);
                    init_idx = init_idx + 1;
                    init_i32 = init_i32 + 1;
                }}
                const alloc_before = bridge.allocations();
                const start_s = bridge.now_seconds();
                const dt: f32 = 0.015625;
                var energy: f64 = 0.0;
                var events: i32 = 0;
                var frame: i32 = 0;
                while frame < {frames} {{
{calls_block}
                    var ei: usize = 0;
                    while ei < {entities} {{
                        const ev = slots[ei].vel;
                        energy = energy + intrinsic.num.assert_exact(f64, (&ev).length_sq());
                        ei = ei + 1;
                    }}
                    frame = frame + 1;
                }}
                const elapsed_s = bridge.now_seconds() - start_s;
                const alloc_after = bridge.allocations();
                const steps = physics.Broadphase_step_count(&bp);
                bridge.report(elapsed_s, energy, events, steps, alloc_after - alloc_before);
                return 42;
            }}
        }}
    }}
}}
"""


def fixture(root, modules, entities, frames, vendor_info):
    root.mkdir(parents=True, exist_ok=True)
    write_text(
        root / "package.toml",
        f"""manifest-version = 1

[package]
name = "game-loop-bench"
version = "0.1.0"
source-root = "src"

[cpp]
include-dirs = ["src/native"]
sources = ["src/native/physics.cpp"]
language-standard = "c++17"

{vendor_info["manifest_section"]}

[targets.app]
kind = "executable"
root-module = "app"
""",
    )
    write_text(root / "src/native/vendor_math.c", VENDOR_C)
    asset_dst = root / vendor_info["rel_asset"]
    asset_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(vendor_info["path"], asset_dst)
    write_text(root / "src/native/physics.hpp", PHYSICS_HPP)
    write_text(root / "src/native/physics.cpp", PHYSICS_CPP)

    write_text(
        root / "src/math/vec3.zeo",
        """pub struct Vec3 { pub x: f32, pub y: f32, pub z: f32 }

impl Vec3 {
    pub inline fn length_sq(self: &Self) -> f32 {
        return self.x * self.x + self.y * self.y + self.z * self.z;
    }

    pub inline fn add_scaled(self: &Self, vx: f32, vy: f32, vz: f32, dt: f32) -> Vec3 {
        return Vec3 {
            x: self.x + vx * dt,
            y: self.y + vy * dt,
            z: self.z + vz * dt,
        };
    }
}
""",
    )
    write_text(
        root / "src/ecs/storage.zeo",
        """use math;

pub interface BodyProps {
    fn inv_mass(self: &Self) -> f32;
    fn restitution(self: &Self) -> f32;
}

pub struct RigidBody {
    pub inv_mass_val: f32,
    pub bounce: f32,
}

impl BodyProps for RigidBody {
    fn inv_mass(self: &Self) -> f32 {
        return self.inv_mass_val;
    }

    fn restitution(self: &Self) -> f32 {
        return self.bounce;
    }
}

pub struct Slot<T> {
    pub pos: math.Vec3,
    pub vel: math.Vec3,
    pub meta: T,
}

pub inline fn step_body<T: BodyProps>(
    slot: &mut Slot<T>,
    accel_y: f32,
    drag: f32,
    dt: f32,
    floor_y: f32,
) -> i32 {
    const meta_ref = &(*slot).meta;
    const m_scale = meta_ref.inv_mass();
    const rest = meta_ref.restitution();
    const damped_x = (*slot).vel.x * drag;
    const damped_y = ((*slot).vel.y + accel_y * m_scale * dt) * drag;
    const damped_z = (*slot).vel.z * drag;
    const next_pos = (&(*slot).pos).add_scaled(damped_x, damped_y, damped_z, dt);
    var nx = next_pos.x;
    var ny = next_pos.y;
    var nz = next_pos.z;
    var vx = damped_x;
    var vy = damped_y;
    var vz = damped_z;
    var bounced: i32 = 0;
    if ny < floor_y {
        ny = floor_y;
        if vy < 0.0 {
            vy = -vy * rest;
        }
        bounced = 1;
    }
    if nx > 8.0 || nx < -8.0 {
        vx = -vx;
    }
    if nz > 8.0 || nz < -8.0 {
        vz = -vz;
    }
    (*slot).pos = math.Vec3 { x: nx, y: ny, z: nz };
    (*slot).vel = math.Vec3 { x: vx, y: vy, z: vz };
    return bounced;
}
""",
    )
    write_text(
        root / "src/bridge/physics.zeo",
        """extern C fn vendor_terrain_height(x: f32, z: f32) -> f32;
extern C fn vendor_now_seconds() -> f64;
extern C fn vendor_report(runtime_seconds: f64, energy: f64, events: i32, steps: i32, allocs: i32) -> void;

cpp import physics from "physics.hpp" { engine::damp_velocity as damp_velocity; engine::allocation_count as allocation_count; }

pub fn terrain_height(x: f32, z: f32) -> f32 {
    unsafe { return vendor_terrain_height(x, z); }
}

pub fn damp(v: f32, drag: f32, dt: f32) -> f32 {
    unsafe { return physics.damp_velocity(v, drag, dt); }
}

pub fn now_seconds() -> f64 {
    unsafe { return vendor_now_seconds(); }
}

pub fn report(runtime_seconds: f64, energy: f64, events: i32, steps: i32, allocs: i32) -> void {
    unsafe { vendor_report(runtime_seconds, energy, events, steps, allocs); }
}

pub fn allocations() -> i32 {
    unsafe { return physics.allocation_count(); }
}
""",
    )
    for m in range(modules):
        write_text(root / f"src/sim{m}/update.zeo", subsystem_source(m))
    write_text(root / "src/app/main.zeo", main_source(modules, entities, frames))


def oracle(modules, entities, frames):
    dt = f32(0.015625)
    gravity = f32(-8.0)
    bp_drag = f32(0.03125)
    sim_drag = f32(1.0) - f32(f32(0.02) * dt)
    slots = []
    for idx in range(entities):
        fi = f32(idx)
        lane = f32(idx % 8)
        slots.append([
            f32(f32(lane - f32(3.5)) * f32(0.5)),
            f32(f32(1.5) + f32(lane * f32(0.25))),
            f32(f32(fi * f32(0.125)) - f32(2.0)),
            f32(f32(0.75) + f32(lane * f32(0.125))),
            f32(0.25),
            f32(f32(-0.5) + f32(lane * f32(0.0625))),
            f32(f32(0.875) + f32(lane * f32(0.03125))),
            f32(0.75),
        ])
    steps = 0
    events = 0
    energy = 0.0
    count = max(modules, entities)
    for _ in range(frames):
        for step in range(count):
            m = step % modules
            e = step % entities
            px, py, pz, vx, vy, vz, inv_m, rest = slots[e]
            steps += 1
            force = f32(gravity * f32(f32(1.0) - f32(bp_drag * dt)))
            state = f32(f32(f32(px * f32(0.125)) + f32(pz * f32(0.125))) - f32(py * f32(0.0625)))
            speed = f32(f32(f32(f32(vx * f32(0.5)) + f32(vy * f32(0.25))) + f32(vz * f32(0.5))) * f32(0.125))
            for _k in range(4):
                state = f32(f32(f32(state * f32(0.75)) + f32(speed * f32(0.25))) + f32(0.03125))
                speed = f32(f32(speed * f32(0.875)) - f32(state * f32(0.125)))
            imp = f32(force + f32(f32(state - speed) * f32(0.25)))
            bias_k = f32((step + ((m % 7) + 1)) % 8)
            bias = f32(f32(0.001) + f32(f32(0.0001) * bias_k))
            sx = f32(px * f32(0.0625))
            sz = f32(pz * f32(0.0625))
            wx = f32(sx - f32(int(sx)))
            wz = f32(sz - f32(int(sz)))
            terrain = f32(f32(f32(0.25 * f32(wx * wx)) + f32(0.125 * f32(wz * wz))) - f32(0.125))
            floor_y = f32(terrain + bias)
            accel_y = f32(f32(-8.0) + f32(imp * f32(0.25)))
            dx = f32(vx * sim_drag)
            dy = f32(f32(vy + f32(f32(accel_y * inv_m) * dt)) * sim_drag)
            dz = f32(vz * sim_drag)
            nx = f32(px + f32(dx * dt))
            ny = f32(py + f32(dy * dt))
            nz = f32(pz + f32(dz * dt))
            nvx, nvy, nvz = dx, dy, dz
            if ny < floor_y:
                ny = floor_y
                if nvy < 0.0:
                    nvy = f32(-nvy * rest)
                events += 1
            if nx > 8.0 or nx < -8.0:
                nvx = -nvx
            if nz > 8.0 or nz < -8.0:
                nvz = -nvz
            slots[e][0], slots[e][1], slots[e][2] = nx, ny, nz
            slots[e][3], slots[e][4], slots[e][5] = nvx, nvy, nvz
        for s in slots:
            energy += float(f32(f32(f32(s[3] * s[3]) + f32(s[4] * s[4])) + f32(s[5] * s[5])))
    return {"steps": steps, "events": events, "energy": energy}


def apply_edit(root, scenario, modules, entities, frames):
    if scenario == "private":
        write_text(root / "src/sim0/update.zeo", subsystem_source(0, private_alt=True))
    elif scenario == "signature":
        write_text(root / "src/sim0/update.zeo", subsystem_source(0, signature_extra=True))
        write_text(root / "src/app/main.zeo", main_source(modules, entities, frames, sig_extra_sim0=True))


def verify_run(result, expected, float_mode):
    if result["exit"] != 42:
        raise RuntimeError(f"game loop exited {result['exit']}: {result['stderr']}")
    obs = json.loads(result["stdout"].strip().splitlines()[-1])
    if obs["allocs"] != 0:
        raise RuntimeError(f"unexpected C++ heap allocations during frame loop: {obs}")
    if obs["steps"] != expected["steps"]:
        raise RuntimeError(f"step count mismatch: {obs['steps']} != {expected['steps']}")
    if not math.isfinite(obs["energy"]) or obs["energy"] <= 0.0 or not math.isfinite(obs["runtime_seconds"]):
        raise RuntimeError(f"non-finite or non-positive observation: {obs}")
    rel_err = abs(obs["energy"] - expected["energy"]) / max(abs(expected["energy"]), 1.0)
    limit = 2e-3 if float_mode == "strict" else 5e-3
    if rel_err > limit:
        raise RuntimeError(f"energy oracle mismatch ({float_mode}): rel_err={rel_err:.6g}, obs={obs['energy']}, expected={expected['energy']}")
    obs["energy_rel_error"] = rel_err
    return obs


def run_build(compiler, root, exe, cache, profile="iteration", float_mode="strict", timeout=180):
    args = [
        str(compiler), "build", str(root / "package.toml"),
        "-o", str(exe), "--cache-dir", str(cache),
        "--profile", profile, "--float-mode", float_mode,
        "--runtime-checks", "on", "--timings", "--explain",
    ]
    res = command(args, exe.with_suffix(".log"), timeout=timeout)
    if res["exit"] != 0:
        raise RuntimeError(f"build failed ({profile}/{float_mode}): {res['stderr']}")
    return res


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", required=True)
    parser.add_argument("--modules", type=int, default=48)
    parser.add_argument("--entities", type=int, default=48)
    parser.add_argument("--frames", type=int, default=20000)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--runtime-samples", type=int, default=5)
    parser.add_argument("--timeout", type=int, default=180)
    args = parser.parse_args()
    if min(args.modules, args.entities, args.frames, args.samples, args.runtime_samples, args.timeout) < 1:
        parser.error("all numeric counts must be positive")
    compiler = args.compiler.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    vendor = build_vendor_lib(args.output)
    expected = oracle(args.modules, args.entities, args.frames)
    exe_ext = ".exe" if os.name == "nt" else ""
    report = {
        "schema": 1,
        "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "host": platform.platform(),
        "machine": platform.machine(),
        "compiler": str(compiler),
        "compiler_sha256": sha256(compiler),
        "notes": args.notes,
        "parameters": {"modules": args.modules, "entities": args.entities, "frames": args.frames,
                       "build_samples": args.samples, "runtime_samples": args.runtime_samples},
        "vendor_lib": {"sha256": vendor["sha256"], "source_sha256": vendor["source_sha256"]},
        "expected": expected,
        "builds": [],
        "runtime": [],
    }
    build_cases = ("cold", "unchanged", "private", "signature")
    for sample in range(args.samples):
        for case in build_cases:
            work = args.output / "builds" / f"{case}-{sample}"
            src_root = work / "src_pkg"
            fixture(src_root, args.modules, args.entities, args.frames, vendor)
            cache = work / "cache"
            exe = work / f"game{exe_ext}"
            if case != "cold":
                run_build(compiler, src_root, exe, cache, timeout=args.timeout)
            if case in ("private", "signature"):
                apply_edit(src_root, case, args.modules, args.entities, args.frames)
            t0 = time.perf_counter()
            built = run_build(compiler, src_root, exe, cache, timeout=args.timeout)
            run_rec = command([str(exe)], work / "run", timeout=args.timeout)
            edit_to_launch = time.perf_counter() - t0
            obs = verify_run(run_rec, expected, "strict")
            counts = built.get("timings", {}).get("counts", {})
            if case in ("unchanged", "private", "signature"):
                if counts.get("cpp_adapter_objects_compiled", 0) or counts.get("cpp_source_objects_compiled", 0):
                    raise RuntimeError(f"{case} Zeo build compiled C++ objects unexpectedly: {counts}")
            if case == "private" and counts.get("c_units_reused", 0) == 0:
                raise RuntimeError(f"private edit failed to reuse unchanged C units: {counts}")
            report["builds"].append({
                "case": case,
                "sample": sample,
                "edit_to_launch_seconds": edit_to_launch,
                "build_seconds": built["seconds"],
                "timings": built.get("timings"),
                "observation": obs,
            })
            print(f"build {case} {sample}: build={built['seconds']:.3f}s obs_rt={obs['runtime_seconds']:.4f}s", flush=True)

    # Frame-step runtime parity: alternating iteration/shipping pairs for strict and fast FP.
    binaries = {}
    rt_root = args.output / "runtime_pkg"
    fixture(rt_root, args.modules, args.entities, args.frames, vendor)
    for mode in ("strict", "fast"):
        for profile in ("iteration", "shipping"):
            exe = args.output / f"rt_{profile}_{mode}{exe_ext}"
            cache = args.output / "rt_cache" / f"{profile}_{mode}"
            built = run_build(compiler, rt_root, exe, cache, profile=profile, float_mode=mode, timeout=args.timeout)
            binaries[(mode, profile)] = (exe, built)

    for mode in ("strict", "fast"):
        for sample in range(args.runtime_samples):
            order = ("iteration", "shipping") if sample % 2 == 0 else ("shipping", "iteration")
            for profile in order:
                exe, _ = binaries[(mode, profile)]
                run_rec = command([str(exe)], args.output / f"rt_{mode}_{profile}_{sample}", timeout=args.timeout)
                obs = verify_run(run_rec, expected, mode)
                report["runtime"].append({
                    "float_mode": mode,
                    "profile": profile,
                    "sample": sample,
                    "process_seconds": run_rec["seconds"],
                    **obs,
                })

    report["build_summary"] = {
        case: {
            "median_build_seconds": statistics.median(r["build_seconds"] for r in report["builds"] if r["case"] == case),
            "max_build_seconds": max(r["build_seconds"] for r in report["builds"] if r["case"] == case),
            "median_edit_to_launch_seconds": statistics.median(r["edit_to_launch_seconds"] for r in report["builds"] if r["case"] == case),
        }
        for case in build_cases
    }
    report["runtime_summary"] = {}
    for mode in ("strict", "fast"):
        it_times = [r["runtime_seconds"] for r in report["runtime"] if r["float_mode"] == mode and r["profile"] == "iteration"]
        sh_times = [r["runtime_seconds"] for r in report["runtime"] if r["float_mode"] == mode and r["profile"] == "shipping"]
        report["runtime_summary"][mode] = {
            "iteration_median_seconds": statistics.median(it_times),
            "iteration_min_seconds": min(it_times),
            "iteration_max_seconds": max(it_times),
            "shipping_median_seconds": statistics.median(sh_times),
            "shipping_min_seconds": min(sh_times),
            "shipping_max_seconds": max(sh_times),
            "iteration_shipping_ratio": statistics.median(it_times) / statistics.median(sh_times),
        }
    (args.output / "report.json").write_text(report_paths.dumps(report) + "\n", encoding="utf-8")
    print(json.dumps({"build_summary": report["build_summary"], "runtime_summary": report["runtime_summary"]}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
