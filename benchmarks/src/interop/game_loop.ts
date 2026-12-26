import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { machine } from "node:os";
import { dirname, join, resolve } from "node:path";
import { cli, digest, median, nativeCompiler, newDirectory, now, runCli, utc } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { countOption, exeSuffix, host, logged, outputOptions, requireExit, windows, writeText } from "../shared/specialty.ts";
import type { CommandResult } from "../shared/harness.ts";

const f32 = Math.fround;

const VENDOR_C = String.raw`#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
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
`;

const PHYSICS_HPP = String.raw`#pragma once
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
`;

const PHYSICS_CPP = String.raw`#include "physics.hpp"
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
`;

type Vendor = { path: string; rel_asset: string; manifest_section: string; sha256: string; source_sha256: string };

async function buildVendor(output: string, timeout: number): Promise<Vendor> {
    const directory = join(output, "vendor_lib_build");
    const source = join(directory, "vendor_math.c");
    writeText(source, VENDOR_C);
    const object = join(directory, windows ? "vendor_math.obj" : "vendor_math.o");
    const library = join(directory, windows ? "vendor_math.lib" : "libvendor_math.a");
    const cc = nativeCompiler();
    const compile = windows ? [cc, "/nologo", "/std:c11", "/O2", "/c", source, "/Fo" + object]
        : [cc, "-std=c11", "-O2", "-c", source, "-o", object];
    const archive = windows ? ["lib", "/nologo", "/OUT:" + library, object] : ["ar", "rcs", library, object];
    requireExit(await logged(compile, join(directory, "cc"), timeout), compile);
    requireExit(await logged(archive, join(directory, windows ? "lib" : "ar"), timeout), archive);
    const relAsset = windows ? "src/native/windows/vendor_math.lib" : "src/native/linux/libvendor_math.a";
    const platform = windows ? "windows-x64" : "linux-x64";
    return { path: library, rel_asset: relAsset, manifest_section: `[native-assets.${platform}]\nlink-inputs = ["${relAsset}"]`,
        sha256: digest(library), source_sha256: digest(source) };
}

function subsystemSource(index: number, signature = false, privateEdit = false): string {
    const sig_param = signature ? ", extra_drag: f32" : "";
    const drag_expr = signature ? "1.0 - (0.02 + extra_drag) * dt" : "bridge.damp(1.0, 0.02, dt)";
    const bias_expr = privateEdit ? "(0.0005 + 0.0005) + 0.0001 * k" : "0.001 + 0.0001 * k";
    const bias_arg = index % 7 + 1;
    return `use math;
use ecs;
use bridge;
use intrinsic;

private fn tuning_bias(index: i32) -> f32 {
    const k = intrinsic.num.value_or(intrinsic.num.round(f32, index % 8, intrinsic.num.nearest_even), 0.0);
    return ${bias_expr};
}

pub fn step_subsystem(
    slot: &mut ecs.Slot<ecs.RigidBody>,
    dt: f32,
    impulse: f32,
    index: i32${sig_param},
) -> i32 {
    const bias = tuning_bias(index + ${bias_arg});
    const px = (*slot).pos.x;
    const pz = (*slot).pos.z;
    const floor_y = bridge.terrain_height(px, pz) + bias;
    const drag_factor = ${drag_expr};
    const accel_y = -8.0 + impulse * 0.25;
    return ecs.step_body::<ecs.RigidBody>(slot, accel_y, drag_factor, dt, floor_y);
}
`;
}

function mainSource(modules: number, entities: number, frames: number, signature = false): string {
    const uses = Array.from({ length: modules }, (_, index) => `use sim${index};\n`).join("");
    const calls: string[] = [];
    for (let step = 0; step < Math.max(modules, entities); step++) {
        const m = step % modules;
        const e = step % entities;
        const extra = signature && m === 0 ? ", 0.0" : "";
        calls.push(`                    const s${step} = slots[${e}];
                    const imp${step} = physics.Broadphase_impulse(&mut bp, s${step}.pos.x, s${step}.pos.y, s${step}.pos.z, s${step}.vel.x, s${step}.vel.y, s${step}.vel.z, dt);
                    events = events + sim${m}.step_subsystem(&mut slots[${e}], dt, imp${step}, ${step}${extra});`);
    }
    const calls_block = calls.join("\n");
    return `use math;
use ecs;
use bridge;
use intrinsic;
${uses}
cpp import physics from "physics.hpp" { engine::Broadphase as Broadphase; }

fn make_slot(index: i32) -> ecs.Slot<ecs.RigidBody> {
    const fi = intrinsic.num.value_or(intrinsic.num.round(f32, index, intrinsic.num.nearest_even), 0.0);
    const lane = intrinsic.num.value_or(intrinsic.num.round(f32, index % 8, intrinsic.num.nearest_even), 0.0);
    return ecs.Slot::<ecs.RigidBody> {
        pos: math.Vec3 { x: (lane - 3.5) * 0.5, y: 1.5 + lane * 0.25, z: (fi * 0.125) - 2.0 },
        vel: math.Vec3 { x: 0.75 + lane * 0.125, y: 0.25, z: -0.5 + lane * 0.0625 },
        meta: ecs.RigidBody { inv_mass_val: 0.875 + lane * 0.03125, bounce: 0.75 },
    };
}

fn main() -> i32 {
    unsafe {
        match physics.Broadphase(-8.0, 0.03125) {
            Result.Err(_) => { return 1; }
            Result.Ok(owner) => {
                var bp = move owner;
                defer physics.destroy(move bp);
                var slots: [ecs.Slot<ecs.RigidBody>; ${entities}] = [make_slot(0); ${entities}];
                var init_idx: usize = 0;
                var init_i32: i32 = 0;
                while init_idx < ${entities} {
                    slots[init_idx] = make_slot(init_i32);
                    init_idx = init_idx + 1;
                    init_i32 = init_i32 + 1;
                }
                const alloc_before = bridge.allocations();
                const start_s = bridge.now_seconds();
                const dt: f32 = 0.015625;
                var energy: f64 = 0.0;
                var events: i32 = 0;
                var frame: i32 = 0;
                while frame < ${frames} {
${calls_block}
                    var ei: usize = 0;
                    while ei < ${entities} {
                        const ev = slots[ei].vel;
                        energy = energy + intrinsic.num.assert_exact(f64, (&ev).length_sq());
                        ei = ei + 1;
                    }
                    frame = frame + 1;
                }
                const elapsed_s = bridge.now_seconds() - start_s;
                const alloc_after = bridge.allocations();
                const steps = physics.Broadphase_step_count(&bp);
                bridge.report(elapsed_s, energy, events, steps, alloc_after - alloc_before);
                return 42;
            }
        }
    }
}
`;
}

export function fixture(root: string, modules: number, entities: number, frames: number, vendor: Vendor): void {
    writeText(join(root, "package.toml"), `manifest-version = 1

[package]
name = "game-loop-bench"
version = "0.1.0"
source-root = "src"

[cpp]
include-dirs = ["src/native"]
sources = ["src/native/physics.cpp"]
language-standard = "c++17"

${vendor.manifest_section}

[targets.app]
kind = "executable"
root-module = "app"
`);
    const asset = join(root, vendor.rel_asset);
    mkdirSync(dirname(asset), { recursive: true });
    copyFileSync(vendor.path, asset);
    writeText(join(root, "src/native/vendor_math.c"), VENDOR_C);
    writeText(join(root, "src/native/physics.hpp"), PHYSICS_HPP);
    writeText(join(root, "src/native/physics.cpp"), PHYSICS_CPP);
    writeText(join(root, "src/math/vec3.zeo"), `pub struct Vec3 { pub x: f32, pub y: f32, pub z: f32 }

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
`);
    writeText(join(root, "src/ecs/storage.zeo"), `use math;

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
`);
    writeText(join(root, "src/bridge/physics.zeo"), `extern C fn vendor_terrain_height(x: f32, z: f32) -> f32;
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
`);
    for (let index = 0; index < modules; index++) writeText(join(root, `src/sim${index}/update.zeo`), subsystemSource(index));
    writeText(join(root, "src/app/main.zeo"), mainSource(modules, entities, frames));
}

export function oracle(modules: number, entities: number, frames: number) {
    const dt = f32(0.015625);
    const gravity = f32(-8.0);
    const bp_drag = f32(0.03125);
    const sim_drag = f32(1.0) - f32(f32(0.02) * dt);
    const slots: number[][] = [];
    for (let idx = 0; idx < entities; idx++) {
        const fi = f32(idx);
        const lane = f32(idx % 8);
        slots.push([
            f32(f32(lane - f32(3.5)) * f32(0.5)),
            f32(f32(1.5) + f32(lane * f32(0.25))),
            f32(f32(fi * f32(0.125)) - f32(2.0)),
            f32(f32(0.75) + f32(lane * f32(0.125))),
            f32(0.25),
            f32(f32(-0.5) + f32(lane * f32(0.0625))),
            f32(f32(0.875) + f32(lane * f32(0.03125))),
            f32(0.75),
        ]);
    }
    let steps = 0;
    let events = 0;
    let energy = 0.0;
    const count = Math.max(modules, entities);
    for (let _ = 0; _ < frames; _++) {
        for (let step = 0; step < count; step++) {
            const m = step % modules;
            const e = step % entities;
            const [px, py, pz, vx, vy, vz, inv_m, rest] = slots[e];
            steps += 1;
            const force = f32(gravity * f32(f32(1.0) - f32(bp_drag * dt)));
            let state = f32(f32(f32(px * f32(0.125)) + f32(pz * f32(0.125))) - f32(py * f32(0.0625)));
            let speed = f32(f32(f32(f32(vx * f32(0.5)) + f32(vy * f32(0.25))) + f32(vz * f32(0.5))) * f32(0.125));
            for (let _k = 0; _k < 4; _k++) {
                state = f32(f32(f32(state * f32(0.75)) + f32(speed * f32(0.25))) + f32(0.03125));
                speed = f32(f32(speed * f32(0.875)) - f32(state * f32(0.125)));
            }
            const imp = f32(force + f32(f32(state - speed) * f32(0.25)));
            const bias_k = f32((step + ((m % 7) + 1)) % 8);
            const bias = f32(f32(0.001) + f32(f32(0.0001) * bias_k));
            const sx = f32(px * f32(0.0625));
            const sz = f32(pz * f32(0.0625));
            const wx = f32(sx - f32(Math.trunc(sx)));
            const wz = f32(sz - f32(Math.trunc(sz)));
            const terrain = f32(f32(f32(0.25 * f32(wx * wx)) + f32(0.125 * f32(wz * wz))) - f32(0.125));
            const floor_y = f32(terrain + bias);
            const accel_y = f32(f32(-8.0) + f32(imp * f32(0.25)));
            const dx = f32(vx * sim_drag);
            const dy = f32(f32(vy + f32(f32(accel_y * inv_m) * dt)) * sim_drag);
            const dz = f32(vz * sim_drag);
            const nx = f32(px + f32(dx * dt));
            let ny = f32(py + f32(dy * dt));
            const nz = f32(pz + f32(dz * dt));
            let [nvx, nvy, nvz] = [dx, dy, dz];
            if (ny < floor_y) {
                ny = floor_y;
                if (nvy < 0.0) {
                    nvy = f32(-nvy * rest);
                }
                events += 1;
            }
            if (nx > 8.0 || nx < -8.0) {
                nvx = -nvx;
            }
            if (nz > 8.0 || nz < -8.0) {
                nvz = -nvz;
            }
            [slots[e][0], slots[e][1], slots[e][2]] = [nx, ny, nz];
            [slots[e][3], slots[e][4], slots[e][5]] = [nvx, nvy, nvz];
        }
        for (const s of slots) {
            energy += (f32(f32(f32(s[3] * s[3]) + f32(s[4] * s[4])) + f32(s[5] * s[5])));
        }
    }
    return { steps, events, energy };
}

export function applyEdit(root: string, scenario: string, modules: number, entities: number, frames: number): void {
    const path = join(root, "src/sim0/update.zeo");
    if (scenario === "private") writeFileSync(path, subsystemSource(0, false, true));
    else if (scenario === "signature") {
        writeFileSync(path, subsystemSource(0, true));
        writeFileSync(join(root, "src/app/main.zeo"), mainSource(modules, entities, frames, true));
    }
}

type Observation = { runtime_seconds: number; energy: number; events: number; steps: number; allocs: number };
function verifyRun(result: CommandResult, expected: ReturnType<typeof oracle>, mode: string) {
    if (result.exit !== 42) throw new Error(`game loop exited ${result.exit}: ${result.stderr}`);
    const observed = JSON.parse(result.stdout.trim().split(/\r?\n/).at(-1)!) as Observation;
    if (observed.allocs !== 0 || observed.steps !== expected.steps) {
        throw new Error(`game loop expected zero allocations and ${expected.steps} steps: ${JSON.stringify(observed)}`);
    }
    if (!Number.isFinite(observed.energy) || observed.energy <= 0 || !Number.isFinite(observed.runtime_seconds)) {
        throw new Error(`invalid observation: ${JSON.stringify(observed)}`);
    }
    const error = Math.abs(observed.energy - expected.energy) / Math.max(Math.abs(expected.energy), 1);
    if (error > (mode === "strict" ? 2e-3 : 5e-3)) throw new Error(`energy oracle mismatch (${mode}): relative error ${error}`);
    return { ...observed, energy_rel_error: error };
}

await runCli(import.meta.main, async () => {
    const args = cli("src/interop/game_loop.ts --compiler PATH --output DIR --notes TEXT [--modules N] [--entities N] [--frames N] [--samples N] [--runtime-samples N] [--timeout SECONDS]", {
        ...outputOptions, modules: countOption(48), entities: countOption(48), frames: countOption(20_000),
        samples: countOption(3), "runtime-samples": countOption(5), timeout: countOption(180),
    });
    if (!args) return 0;
    const count = (name: string) => Number(args.required(name));
    const modules = count("modules"), entities = count("entities"), frames = count("frames");
    const samples = count("samples"), runtimeSamples = count("runtime-samples"), timeout = count("timeout");
    const compiler = resolve(args.required("compiler")), output = resolve(args.required("output")), notes = args.required("notes");
    newDirectory(output);
    const started = utc();
    const vendor = await buildVendor(output, timeout);
    const expected = oracle(modules, entities, frames);
    const buildCases = ["cold", "unchanged", "private", "signature"];
    const builds: { case: string; build_seconds: number; edit_to_launch_seconds: number; sample: number;
        timings: unknown; observation: Observation }[] = [];
    const runtime: (Observation & { float_mode: string; profile: string; sample: number; process_seconds: number })[] = [];

    async function build(root: string, exe: string, cache: string, profile = "iteration", mode = "strict") {
        const command = [compiler, "build", join(root, "package.toml"), "-o", exe, "--cache-dir", cache,
            "--profile", profile, "--float-mode", mode, "--runtime-checks", "on", "--timings", "--explain"];
        const log = exeSuffix ? exe.slice(0, -exeSuffix.length) : exe;
        return requireExit(await logged(command, log, timeout), command);
    }

    for (let sample = 0; sample < samples; sample++) {
        for (const scenario of buildCases) {
            const work = join(output, "builds", `${scenario}-${sample}`);
            const root = join(work, "src_pkg"), cache = join(work, "cache"), exe = join(work, "game" + exeSuffix);
            fixture(root, modules, entities, frames, vendor);
            if (scenario !== "cold") await build(root, exe, cache);
            applyEdit(root, scenario, modules, entities, frames);
            const start = now();
            const built = await build(root, exe, cache);
            const run = await logged([exe], join(work, "run"), timeout);
            const interval = now() - start;
            const obs = verifyRun(run, expected, "strict");
            const counts = built.timings?.counts ?? {};
            if (scenario !== "cold" && (counts.cpp_adapter_objects_compiled || counts.cpp_source_objects_compiled)) {
                throw new Error(`${scenario} Zeo build compiled C++ objects unexpectedly: ${JSON.stringify(counts)}`);
            }
            if (scenario === "private" && !counts.c_units_reused) throw new Error("private edit failed to reuse unchanged C units");
            builds.push({ case: scenario, sample, edit_to_launch_seconds: interval, build_seconds: built.seconds, timings: built.timings ?? null, observation: obs });
            console.log(`build ${scenario} ${sample}: build=${built.seconds.toFixed(3)}s obs_rt=${obs.runtime_seconds.toFixed(4)}s`);
        }
    }

    const runtimeRoot = join(output, "runtime_pkg");
    fixture(runtimeRoot, modules, entities, frames, vendor);
    const modes = ["strict", "fast"], profiles = ["iteration", "shipping"];
    const executable = (profile: string, mode: string) => join(output, `rt_${profile}_${mode}${exeSuffix}`);
    for (const mode of modes) {
        for (const profile of profiles) {
            await build(runtimeRoot, executable(profile, mode), join(output, "rt_cache", `${profile}_${mode}`), profile, mode);
        }
    }
    for (const mode of modes) {
        for (let sample = 0; sample < runtimeSamples; sample++) {
            for (const profile of sample % 2 === 0 ? profiles : profiles.toReversed()) {
                const run = await logged([executable(profile, mode)], join(output, `rt_${mode}_${profile}_${sample}`), timeout);
                runtime.push({ float_mode: mode, profile, sample, process_seconds: run.seconds, ...verifyRun(run, expected, mode) });
            }
        }
    }

    const buildSummary = Object.fromEntries(buildCases.map(scenario => {
        const selected = builds.filter(row => row.case === scenario);
        return [scenario, {
            median_build_seconds: median(selected.map(row => row.build_seconds)),
            max_build_seconds: Math.max(...selected.map(row => row.build_seconds)),
            median_edit_to_launch_seconds: median(selected.map(row => row.edit_to_launch_seconds)),
        }];
    }));
    const runtimeSummary = Object.fromEntries(modes.map(mode => {
        const times = (profile: string) => runtime.filter(row => row.float_mode === mode && row.profile === profile)
            .map(row => row.runtime_seconds);
        const iteration = times("iteration"), shipping = times("shipping");
        return [mode, {
            iteration_median_seconds: median(iteration), iteration_min_seconds: Math.min(...iteration), iteration_max_seconds: Math.max(...iteration),
            shipping_median_seconds: median(shipping), shipping_min_seconds: Math.min(...shipping), shipping_max_seconds: Math.max(...shipping),
            iteration_shipping_ratio: median(iteration)! / median(shipping)!,
        }];
    }));
    save(join(output, "report.json"), {
        schema: 1, started_utc: started, host: host(), machine: machine(), compiler, compiler_sha256: digest(compiler), notes,
        parameters: { modules, entities, frames, build_samples: samples, runtime_samples: runtimeSamples },
        vendor_lib: { sha256: vendor.sha256, source_sha256: vendor.source_sha256 }, expected, builds, runtime,
        build_summary: buildSummary, runtime_summary: runtimeSummary,
    });
    console.log(JSON.stringify({ build_summary: buildSummary, runtime_summary: runtimeSummary }, null, 2));
    return 0;
});
