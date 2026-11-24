#!/usr/bin/env node
/**
 * control-zeo: Isolated verification harness for the `zeo` CLI and `zeo-lsp` server.
 *
 * Manages per-run scratch workspaces (`build/verify-zeo/runs/<run-id>/`) and durable
 * proof artifacts (`build/verify-zeo/evidence/<run-id>/`) without mutating tracked repo files.
 */

import crypto from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, "..", "..", "..", "..");
const VERIFY_ROOT = path.join(REPO_ROOT, "build", "verify-zeo");
const RUNS_ROOT = path.join(VERIFY_ROOT, "runs");
const EVIDENCE_ROOT = path.join(VERIFY_ROOT, "evidence");

function usage() {
  return [
    "Usage: control-zeo.mjs <subcommand> [options]",
    "",
    "Subcommands:",
    "  launch         [--run <id>] [--skip-build]",
    "  doctor         --run <id>",
    "  cli            --run <id> --feature <name> --entry <entry> --step <step> [--cwd <dir>] [--expect-exit <N>] [--env K=V]... -- <zeo-args...>",
    "  exec           --run <id> --feature <name> --entry <entry> --step <step> [--cwd <dir>] [--expect-exit <N>] -- <program> [args...]",
    "  inspect-cache  --run <id> --feature <name> --entry <entry> --step <step> --cache-dir <dir>",
    "  lsp            --run <id> --feature <name> --entry <entry> --step <step> --workspace <dir> --file <rel-path> [--symbols] [--hover L:C] [--definition L:C] [--break-text SRC]",
    "  cleanup        --run <id>",
  ].join("\n");
}

function fail(message, extra = null) {
  if (extra) {
    console.error(JSON.stringify({ ok: false, error: message, ...extra }, null, 2));
  } else {
    console.error(`control-zeo error: ${message}`);
  }
  process.exit(1);
}

function validateId(value, label) {
  if (!value || !/^[A-Za-z0-9._-]+$/.test(value) || value === "." || value === "..") {
    fail(`invalid ${label}: ${JSON.stringify(value)} (expected [A-Za-z0-9._-]+)`);
  }
  return value;
}

function generateRunId() {
  const now = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  const stamp = [
    now.getUTCFullYear(),
    pad(now.getUTCMonth() + 1),
    pad(now.getUTCDate()),
    "-",
    pad(now.getUTCHours()),
    pad(now.getUTCMinutes()),
    pad(now.getUTCSeconds()),
  ].join("");
  const rand = crypto.randomBytes(3).toString("hex");
  return `${stamp}-${rand}`;
}

function splitDoubleDash(argv) {
  const idx = argv.indexOf("--");
  if (idx === -1) {
    return { opts: argv, trailing: [] };
  }
  return { opts: argv.slice(0, idx), trailing: argv.slice(idx + 1) };
}

function parseFlags(argv, multiKeys = new Set()) {
  const flags = {};
  for (const key of multiKeys) {
    flags[key] = [];
  }
  let i = 0;
  while (i < argv.length) {
    const token = argv[i];
    if (!token.startsWith("--")) {
      fail(`unexpected positional argument before '--': ${token}`);
    }
    const key = token.slice(2);
    if (key === "skip-build" || key === "symbols") {
      flags[key] = true;
      i += 1;
      continue;
    }
    if (i + 1 >= argv.length) {
      fail(`option --${key} requires a value`);
    }
    const value = argv[i + 1];
    if (multiKeys.has(key)) {
      flags[key].push(value);
    } else {
      flags[key] = value;
    }
    i += 2;
  }
  return flags;
}

function sha256File(filePath) {
  const hash = crypto.createHash("sha256");
  hash.update(fs.readFileSync(filePath));
  return hash.digest("hex");
}

function statePathFor(runId) {
  return path.join(RUNS_ROOT, runId, "state.json");
}

function loadState(runId) {
  const valid = validateId(runId, "run id");
  const file = statePathFor(valid);
  if (!fs.existsSync(file)) {
    fail(`run '${valid}' has no state at ${file}; run launch first`);
  }
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function saveState(state) {
  const file = statePathFor(state.runId);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const temp = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(temp, JSON.stringify(state, null, 2) + "\n", "utf8");
  fs.renameSync(temp, file);
}

function mergeToolchainEnv(toolchainEnv, extraPairs = []) {
  const env = { ...process.env };
  const setCaseAware = (key, value) => {
    const existing = Object.keys(env).filter(
      (k) => k.toLowerCase() === key.toLowerCase() && k !== key,
    );
    for (const oldKey of existing) {
      delete env[oldKey];
    }
    env[key] = value;
  };
  if (toolchainEnv && typeof toolchainEnv === "object") {
    for (const [key, value] of Object.entries(toolchainEnv)) {
      if (value === null || value === undefined) {
        continue;
      }
      if (Array.isArray(value)) {
        const joined = value.join(path.delimiter);
        if (key.toLowerCase() === "path") {
          setCaseAware(process.platform === "win32" ? "Path" : "PATH", joined);
        } else {
          setCaseAware(key, joined);
        }
      } else {
        setCaseAware(key, String(value));
      }
    }
  }
  for (const pair of extraPairs) {
    const eq = pair.indexOf("=");
    if (eq <= 0) {
      fail(`--env expects KEY=VALUE, got ${JSON.stringify(pair)}`);
    }
    const key = pair.slice(0, eq);
    const val = pair.slice(eq + 1);
    setCaseAware(key, val);
  }
  return env;
}

function captureToolchainEnv() {
  if (process.platform === "win32") {
    const script = path.join(REPO_ROOT, "scripts", "compiler-env.ps1");
    const res = spawnSync(
      "powershell",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script],
      { cwd: REPO_ROOT, encoding: "utf8" },
    );
    if (res.status !== 0) {
      fail(`failed to capture Windows MSVC environment: ${res.stderr || res.stdout}`);
    }
    try {
      return JSON.parse(res.stdout.trim());
    } catch (err) {
      fail(`invalid JSON from compiler-env.ps1: ${err.message}`);
    }
  }
  return { CC: process.env.CC ?? null };
}

function gitHeadShort() {
  const res = spawnSync("git", ["rev-parse", "--short", "HEAD"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  return res.status === 0 ? res.stdout.trim() : "unknown";
}

function buildInfo(binPath) {
  const res = spawnSync(binPath, ["--build-info"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  if (res.status !== 0) {
    fail(`${path.basename(binPath)} --build-info failed: ${res.stderr || res.stdout}`);
  }
  return res.stdout.trim();
}

function ensureCleanDir(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
}

function copyDirRecursive(src, dst) {
  fs.mkdirSync(dst, { recursive: true });
  for (const entry of fs.readdirSync(src, { withFileTypes: true })) {
    const s = path.join(src, entry.name);
    const d = path.join(dst, entry.name);
    if (entry.isDirectory()) {
      copyDirRecursive(s, d);
    } else if (entry.isFile()) {
      fs.copyFileSync(s, d);
    }
  }
}

function resolveUnderWorkspace(state, maybeRel, defaultPath) {
  if (!maybeRel) {
    return defaultPath;
  }
  return path.isAbsolute(maybeRel)
    ? path.resolve(maybeRel)
    : path.resolve(state.workspaceDir, maybeRel);
}

function writeEvidence(state, feature, step, payload, stdoutText = null, stderrText = null) {
  const validFeature = validateId(feature, "feature name");
  const validStep = validateId(step, "step name");
  const dir = path.join(state.evidenceDir, validFeature);
  fs.mkdirSync(dir, { recursive: true });
  const record = { ...payload };
  if (stdoutText !== null) {
    const stdoutFile = path.join(dir, `${validStep}.stdout.txt`);
    fs.writeFileSync(stdoutFile, stdoutText, "utf8");
    record.stdoutFile = path.relative(REPO_ROOT, stdoutFile);
    record.stdoutPreview = stdoutText.slice(0, 600);
  }
  if (stderrText !== null) {
    const stderrFile = path.join(dir, `${validStep}.stderr.txt`);
    fs.writeFileSync(stderrFile, stderrText, "utf8");
    record.stderrFile = path.relative(REPO_ROOT, stderrFile);
    record.stderrPreview = stderrText.slice(0, 600);
  }
  const metaFile = path.join(dir, `${validStep}.json`);
  fs.writeFileSync(metaFile, JSON.stringify(record, null, 2) + "\n", "utf8");
  return { metaFile, record };
}

function cmdLaunch(argv) {
  const { opts, trailing } = splitDoubleDash(argv);
  if (trailing.length > 0) {
    fail("launch does not take arguments after '--'");
  }
  const flags = parseFlags(opts);
  const runId = validateId(flags.run ?? generateRunId(), "run id");
  const runDir = path.join(RUNS_ROOT, runId);
  const workspaceDir = path.join(runDir, "workspace");
  const cacheDir = path.join(runDir, "cache");
  const outDir = path.join(runDir, "out");
  const evidenceDir = path.join(EVIDENCE_ROOT, runId);

  if (!flags["skip-build"]) {
    const build = spawnSync(
      "cargo",
      ["build", "--release", "--locked", "--bin", "zeo", "--bin", "zeo-lsp"],
      { cwd: REPO_ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    );
    if (build.status !== 0) {
      fail("cargo release build failed", {
        stdout: build.stdout,
        stderr: build.stderr,
      });
    }
  }

  const targetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(REPO_ROOT, process.env.CARGO_TARGET_DIR)
    : path.join(REPO_ROOT, "target");
  const exe = process.platform === "win32" ? ".exe" : "";
  const zeoBin = path.join(targetDir, "release", `zeo${exe}`);
  const lspBin = path.join(targetDir, "release", `zeo-lsp${exe}`);
  if (!fs.existsSync(zeoBin)) {
    fail(`missing compiler binary at ${zeoBin}`);
  }
  if (!fs.existsSync(lspBin)) {
    fail(`missing language server binary at ${lspBin}`);
  }

  const toolchainEnv = captureToolchainEnv();

  ensureCleanDir(runDir);
  fs.mkdirSync(workspaceDir, { recursive: true });
  fs.mkdirSync(cacheDir, { recursive: true });
  fs.mkdirSync(outDir, { recursive: true });
  fs.mkdirSync(evidenceDir, { recursive: true });

  // Seed clean offline fixtures without touching any pre-existing build output.
  fs.copyFileSync(
    path.join(REPO_ROOT, "examples", "rectangle.zeo"),
    path.join(workspaceDir, "rectangle.zeo"),
  );
  fs.copyFileSync(
    path.join(REPO_ROOT, "tests", "fixtures", "incorrect_type.zeo"),
    path.join(workspaceDir, "incorrect_type.zeo"),
  );
  const fixtureLayout = path.join(REPO_ROOT, "tests", "fixtures", "test_layout");
  const dstLayout = path.join(workspaceDir, "test_layout");
  fs.mkdirSync(path.join(dstLayout, "build"), { recursive: true });
  fs.copyFileSync(path.join(fixtureLayout, "package.toml"), path.join(dstLayout, "package.toml"));
  copyDirRecursive(path.join(fixtureLayout, "src"), path.join(dstLayout, "src"));

  const state = {
    runId,
    createdAt: new Date().toISOString(),
    repoRoot: REPO_ROOT,
    gitHead: gitHeadShort(),
    runDir,
    workspaceDir,
    cacheDir,
    outDir,
    evidenceDir,
    zeoBin,
    zeoSha256: sha256File(zeoBin),
    zeoBuildInfo: buildInfo(zeoBin),
    lspBin,
    lspSha256: sha256File(lspBin),
    lspBuildInfo: buildInfo(lspBin),
    toolchainEnv,
    pids: [],
  };
  saveState(state);

  console.log(
    JSON.stringify(
      {
        ok: true,
        runId: state.runId,
        gitHead: state.gitHead,
        zeoBin: path.relative(REPO_ROOT, state.zeoBin),
        zeoSha256: state.zeoSha256,
        lspBin: path.relative(REPO_ROOT, state.lspBin),
        lspSha256: state.lspSha256,
        workspaceDir: path.relative(REPO_ROOT, state.workspaceDir),
        evidenceDir: path.relative(REPO_ROOT, state.evidenceDir),
        seededFixtures: ["rectangle.zeo", "incorrect_type.zeo", "test_layout/"],
      },
      null,
      2,
    ),
  );
}

function cmdDoctor(argv) {
  const { opts, trailing } = splitDoubleDash(argv);
  if (trailing.length > 0) {
    fail("doctor does not take trailing arguments");
  }
  const flags = parseFlags(opts);
  const state = loadState(flags.run);
  const checks = [];
  const record = (name, ok, detail) => checks.push({ name, ok, detail });

  // 1. Directory isolation
  const dirsExist =
    fs.existsSync(state.workspaceDir) &&
    fs.existsSync(state.cacheDir) &&
    fs.existsSync(state.evidenceDir);
  const evidenceOutsideRun =
    !path.resolve(state.evidenceDir).startsWith(path.resolve(state.runDir) + path.sep);
  record("isolated_dirs", dirsExist && evidenceOutsideRun, {
    workspaceExists: fs.existsSync(state.workspaceDir),
    cacheExists: fs.existsSync(state.cacheDir),
    evidenceExists: fs.existsSync(state.evidenceDir),
    evidenceOutsideRun,
  });

  // 2. Binary digests & build-info parity
  const zeoExists = fs.existsSync(state.zeoBin);
  const lspExists = fs.existsSync(state.lspBin);
  const zeoMatch = zeoExists && sha256File(state.zeoBin) === state.zeoSha256;
  const lspMatch = lspExists && sha256File(state.lspBin) === state.lspSha256;
  const zeoInfo = zeoExists ? buildInfo(state.zeoBin) : "";
  const lspInfo = lspExists ? buildInfo(state.lspBin) : "";
  const parserLine = (info) =>
    info.split(/\r?\n/).find((l) => l.startsWith("manifest parser:")) ?? "";
  const parserMatch = Boolean(parserLine(zeoInfo)) && parserLine(zeoInfo) === parserLine(lspInfo);
  record("binaries", zeoMatch && lspMatch && parserMatch, {
    zeoShaMatch: zeoMatch,
    lspShaMatch: lspMatch,
    manifestParserMatch: parserMatch,
    manifestParser: parserLine(zeoInfo),
  });

  // 3. Seeded offline fixtures
  const seededFiles = [
    path.join(state.workspaceDir, "rectangle.zeo"),
    path.join(state.workspaceDir, "incorrect_type.zeo"),
    path.join(state.workspaceDir, "test_layout", "package.toml"),
  ];
  const missingSeeds = seededFiles.filter((f) => !fs.existsSync(f));
  record("seeded_fixtures", missingSeeds.length === 0, {
    missing: missingSeeds.map((f) => path.relative(state.workspaceDir, f)),
  });

  // 4. Host C compiler & ambient MSVC env check
  const env = mergeToolchainEnv(state.toolchainEnv);
  const ambientCl = Boolean(process.env.CL || process.env._CL_);
  let ccOk = false;
  let ccDetail = "";
  if (process.platform === "win32") {
    const compiler = state.toolchainEnv?.CC || "cl.exe";
    const where = spawnSync("where.exe", [compiler], { env, encoding: "utf8" });
    if (where.status === 0) {
      const invoke = spawnSync(compiler, [], { env, encoding: "utf8" });
      ccDetail = (invoke.stderr || invoke.stdout || "").split(/\r?\n/)[0]?.trim() || "cl reachable";
      ccOk = invoke.error == null;
    } else {
      ccDetail = `where.exe ${compiler} failed`;
    }
    record("c_toolchain", ccOk && !ambientCl, {
      compiler,
      ambientClOrUnderscoreCl: ambientCl,
      banner: ccDetail,
    });
  } else {
    const compiler = state.toolchainEnv?.CC || "cc";
    const ver = spawnSync(compiler, ["--version"], { env, encoding: "utf8" });
    ccOk = ver.status === 0;
    ccDetail = (ver.stdout || ver.stderr || "").split(/\r?\n/)[0]?.trim() || "";
    record("c_toolchain", ccOk, { compiler, banner: ccDetail });
  }

  // 5. Informational WASI probe (non-fatal for native workflows)
  const wasi = zeoExists
    ? spawnSync(state.zeoBin, ["doctor", "wasm"], { env, encoding: "utf8" })
    : { status: 1, stdout: "", stderr: "missing zeo binary" };
  const info = {
    wasiReady: wasi.status === 0,
    wasiDetail: (wasi.status === 0 ? wasi.stdout : wasi.stderr).trim().split(/\r?\n/)[0] ?? "",
  };

  const ok = checks.every((c) => c.ok);
  console.log(JSON.stringify({ ok, runId: state.runId, checks, info }, null, 2));
  process.exit(ok ? 0 : 1);
}

function cmdCliOrExec(kind, argv) {
  const { opts, trailing } = splitDoubleDash(argv);
  const flags = parseFlags(opts, new Set(["env"]));
  const state = loadState(flags.run);
  if (!flags.feature || !flags.entry || !flags.step) {
    fail(`${kind} requires --run, --feature, --entry, and --step`);
  }
  if (trailing.length === 0) {
    fail(`${kind} requires command arguments after '--'`);
  }

  const cwd = resolveUnderWorkspace(state, flags.cwd, state.workspaceDir);
  const env = mergeToolchainEnv(state.toolchainEnv, flags.env);

  let exePath;
  let cmdArgs;
  if (kind === "cli") {
    exePath = state.zeoBin;
    cmdArgs = trailing;
  } else {
    const rawProg = trailing[0];
    exePath = path.isAbsolute(rawProg) ? path.resolve(rawProg) : path.resolve(cwd, rawProg);
    cmdArgs = trailing.slice(1);
  }

  const start = Date.now();
  const res = spawnSync(exePath, cmdArgs, { cwd, env, encoding: "utf8" });
  const durationMs = Date.now() - start;
  const exitCode = res.status ?? (res.error ? 1 : 0);
  const stderr = res.error ? `${res.stderr ?? ""}\n${res.error.message}`.trim() : (res.stderr ?? "");
  const stdout = res.stdout ?? "";

  const { metaFile, record } = writeEvidence(
    state,
    flags.feature,
    flags.step,
    {
      runId: state.runId,
      feature: flags.feature,
      entry: flags.entry,
      step: flags.step,
      kind,
      command: exePath,
      args: cmdArgs,
      cwd,
      exitCode,
      durationMs,
    },
    stdout,
    stderr,
  );

  let ok = true;
  if (flags["expect-exit"] !== undefined) {
    const expected = Number.parseInt(flags["expect-exit"], 10);
    if (Number.isNaN(expected)) {
      fail(`--expect-exit must be an integer, got ${flags["expect-exit"]}`);
    }
    ok = exitCode === expected;
  } else {
    ok = exitCode === 0;
  }

  console.log(
    JSON.stringify(
      {
        ok,
        exitCode,
        durationMs,
        evidence: path.relative(REPO_ROOT, metaFile),
        stdoutPreview: record.stdoutPreview,
        stderrPreview: record.stderrPreview,
      },
      null,
      2,
    ),
  );
  process.exit(ok ? 0 : 1);
}

function walkFiles(dir) {
  const out = [];
  if (!fs.existsSync(dir)) {
    return out;
  }
  const stack = [dir];
  while (stack.length > 0) {
    const cur = stack.pop();
    for (const entry of fs.readdirSync(cur, { withFileTypes: true })) {
      const full = path.join(cur, entry.name);
      if (entry.isDirectory()) {
        stack.push(full);
      } else if (entry.isFile()) {
        const st = fs.statSync(full);
        out.push({ path: full, size: st.size, ext: path.extname(entry.name) || "(none)" });
      }
    }
  }
  return out;
}

function cmdInspectCache(argv) {
  const { opts, trailing } = splitDoubleDash(argv);
  if (trailing.length > 0) {
    fail("inspect-cache does not take arguments after '--'");
  }
  const flags = parseFlags(opts);
  const state = loadState(flags.run);
  if (!flags.feature || !flags.entry || !flags.step || !flags["cache-dir"]) {
    fail("inspect-cache requires --run, --feature, --entry, --step, and --cache-dir");
  }

  const cacheDir = resolveUnderWorkspace(state, flags["cache-dir"], state.cacheDir);
  const exists = fs.existsSync(cacheDir);
  const buckets = {};
  let totalFiles = 0;
  let totalBytes = 0;

  if (exists) {
    for (const entry of fs.readdirSync(cacheDir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const full = path.join(cacheDir, entry.name);
      if (entry.isDirectory()) {
        const files = walkFiles(full);
        const bytes = files.reduce((acc, f) => acc + f.size, 0);
        const extensions = {};
        for (const f of files) {
          extensions[f.ext] = (extensions[f.ext] ?? 0) + 1;
        }
        buckets[entry.name] = { files: files.length, bytes, extensions };
        totalFiles += files.length;
        totalBytes += bytes;
      } else if (entry.isFile()) {
        const size = fs.statSync(full).size;
        buckets[entry.name] = { files: 1, bytes: size };
        totalFiles += 1;
        totalBytes += size;
      }
    }
  }

  const summary = {
    runId: state.runId,
    feature: flags.feature,
    entry: flags.entry,
    step: flags.step,
    kind: "inspect-cache",
    cacheDir,
    exists,
    totalFiles,
    totalBytes,
    buckets,
  };
  const { metaFile } = writeEvidence(state, flags.feature, flags.step, summary);
  console.log(JSON.stringify({ ok: exists, evidence: path.relative(REPO_ROOT, metaFile), ...summary }, null, 2));
  process.exit(exists ? 0 : 1);
}

function createLspClient(state, cwd) {
  const child = spawn(state.lspBin, [], {
    cwd,
    env: mergeToolchainEnv(state.toolchainEnv),
    stdio: ["pipe", "pipe", "pipe"],
  });
  state.pids = Array.from(new Set([...(state.pids ?? []), child.pid]));
  saveState(state);

  let buffer = Buffer.alloc(0);
  let stderrLog = "";
  const pending = new Map();
  const notifications = [];
  const waiters = [];
  let closed = false;
  let closeCode = null;
  let nextId = 1;

  const notifyWaiters = () => {
    for (let i = waiters.length - 1; i >= 0; i -= 1) {
      const w = waiters[i];
      const match = notifications.find((n, idx) => idx >= w.fromIdx && w.pred(n));
      if (match) {
        clearTimeout(w.timer);
        waiters.splice(i, 1);
        w.resolve(match);
      }
    }
  };

  const cleanupClose = (code) => {
    closed = true;
    closeCode = code;
    state.pids = (state.pids ?? []).filter((p) => p !== child.pid);
    try {
      saveState(state);
    } catch {
      // ignore if cleanup removed run dir concurrently
    }
    for (const [id, entry] of pending.entries()) {
      clearTimeout(entry.timer);
      entry.reject(new Error(`zeo-lsp exited (${code}) before answering request ${id}`));
    }
    pending.clear();
    for (const w of waiters.splice(0, waiters.length)) {
      clearTimeout(w.timer);
      w.reject(new Error(`zeo-lsp exited (${code}) while waiting for notification`));
    }
  };

  child.on("exit", (code) => cleanupClose(code));
  child.stderr.on("data", (chunk) => {
    stderrLog += chunk.toString("utf8");
  });
  child.stdout.on("data", (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    while (true) {
      const sep = buffer.indexOf("\r\n\r\n");
      if (sep === -1) {
        break;
      }
      const header = buffer.slice(0, sep).toString("ascii");
      const match = /Content-Length:\s*(\d+)/i.exec(header);
      if (!match) {
        throw new Error(`malformed LSP header: ${header}`);
      }
      const length = Number.parseInt(match[1], 10);
      const bodyStart = sep + 4;
      if (buffer.length < bodyStart + length) {
        break;
      }
      const body = buffer.slice(bodyStart, bodyStart + length).toString("utf8");
      buffer = buffer.slice(bodyStart + length);
      const msg = JSON.parse(body);
      if (Object.hasOwn(msg, "id") && !Object.hasOwn(msg, "method")) {
        const entry = pending.get(msg.id);
        if (entry) {
          clearTimeout(entry.timer);
          pending.delete(msg.id);
          entry.resolve(msg);
        }
      } else if (Object.hasOwn(msg, "method") && !Object.hasOwn(msg, "id")) {
        notifications.push(msg);
        notifyWaiters();
      } else if (Object.hasOwn(msg, "method") && Object.hasOwn(msg, "id")) {
        sendRaw({ jsonrpc: "2.0", id: msg.id, result: null });
      }
    }
  });

  function sendRaw(obj) {
    const payload = Buffer.from(JSON.stringify(obj), "utf8");
    const frame = Buffer.concat([
      Buffer.from(`Content-Length: ${payload.length}\r\n\r\n`, "ascii"),
      payload,
    ]);
    child.stdin.write(frame);
  }

  function request(method, params, timeoutMs = 15000) {
    const id = nextId;
    nextId += 1;
    return new Promise((resolve, reject) => {
      if (closed) {
        reject(new Error(`zeo-lsp already closed (${closeCode})`));
        return;
      }
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`LSP request '${method}' timed out after ${timeoutMs}ms`));
      }, timeoutMs);
      pending.set(id, { resolve, reject, timer });
      sendRaw({ jsonrpc: "2.0", id, method, params });
    });
  }

  function notify(method, params) {
    sendRaw({ jsonrpc: "2.0", method, params });
  }

  function waitNotification(fromIdx, pred, label, timeoutMs = 15000) {
    const existing = notifications.find((n, idx) => idx >= fromIdx && pred(n));
    if (existing) {
      return Promise.resolve(existing);
    }
    return new Promise((resolve, reject) => {
      if (closed) {
        reject(new Error(`zeo-lsp closed before '${label}'`));
        return;
      }
      const timer = setTimeout(() => {
        const idx = waiters.findIndex((w) => w.resolve === resolve);
        if (idx !== -1) {
          waiters.splice(idx, 1);
        }
        reject(new Error(`timed out waiting for '${label}' after ${timeoutMs}ms`));
      }, timeoutMs);
      waiters.push({ fromIdx, pred, resolve, reject, timer });
    });
  }

  function cursor() {
    return notifications.length;
  }

  async function close() {
    if (!closed) {
      try {
        await request("shutdown", null, 5000);
        notify("exit", null);
      } catch {
        // force terminate below if shutdown did not complete cleanly
      }
    }
    await new Promise((resolve) => {
      if (closed) {
        resolve();
        return;
      }
      const timer = setTimeout(() => {
        try {
          child.kill("SIGTERM");
        } catch {
          // ignore
        }
        resolve();
      }, 3000);
      child.once("exit", () => {
        clearTimeout(timer);
        resolve();
      });
    });
    return { exitCode: closeCode, stderr: stderrLog };
  }

  return { request, notify, waitNotification, cursor, close };
}

function parseLineCol(spec, label) {
  const parts = String(spec).split(":");
  if (parts.length !== 2) {
    fail(`${label} expects LINE:COLUMN (0-based), got ${JSON.stringify(spec)}`);
  }
  const line = Number.parseInt(parts[0], 10);
  const character = Number.parseInt(parts[1], 10);
  if (Number.isNaN(line) || Number.isNaN(character) || line < 0 || character < 0) {
    fail(`${label} requires non-negative integers LINE:COLUMN, got ${JSON.stringify(spec)}`);
  }
  return { line, character };
}

async function queryWithRetry(client, method, params) {
  const deadline = Date.now() + 8000;
  while (true) {
    const resp = await client.request(method, params);
    if (!resp.error) {
      return resp.result;
    }
    if (resp.error.code === -32801 && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 50));
      continue;
    }
    throw new Error(`${method} failed (${resp.error.code}): ${resp.error.message}`);
  }
}

async function cmdLsp(argv) {
  const { opts, trailing } = splitDoubleDash(argv);
  if (trailing.length > 0) {
    fail("lsp does not take trailing arguments");
  }
  const flags = parseFlags(opts);
  const state = loadState(flags.run);
  if (!flags.feature || !flags.entry || !flags.step || !flags.workspace || !flags.file) {
    fail("lsp requires --run, --feature, --entry, --step, --workspace, and --file");
  }

  const wsDir = resolveUnderWorkspace(state, flags.workspace, state.workspaceDir);
  const filePath = path.resolve(wsDir, flags.file);
  if (!fs.existsSync(filePath)) {
    fail(`LSP target file not found: ${filePath}`);
  }
  const originalBytes = fs.readFileSync(filePath);
  const originalText = originalBytes.toString("utf8");
  const wsUri = pathToFileURL(wsDir).href;
  const docUri = pathToFileURL(filePath).href;

  const client = createLspClient(state, wsDir);
  const transcript = {};
  let ok = true;

  try {
    const init = await client.request("initialize", {
      processId: process.pid,
      rootUri: wsUri,
      workspaceFolders: [{ uri: wsUri, name: path.basename(wsDir) }],
      capabilities: {
        textDocument: {
          hover: { contentFormat: ["markdown", "plaintext"] },
          definition: {},
          documentSymbol: {},
          publishDiagnostics: { relatedInformation: true },
        },
      },
    });
    if (init.error) {
      throw new Error(`initialize error: ${JSON.stringify(init.error)}`);
    }
    transcript.serverInfo = init.result?.serverInfo ?? null;
    client.notify("initialized", {});

    const c1 = client.cursor();
    client.notify("textDocument/didOpen", {
      textDocument: { uri: docUri, languageId: "zeo", version: 1, text: originalText },
    });
    const diagOpen = await client.waitNotification(
      c1,
      (n) =>
        n.method === "textDocument/publishDiagnostics" &&
        n.params?.uri === docUri &&
        n.params?.version === 1,
      "publishDiagnostics v1",
    );
    transcript.openDiagnostics = diagOpen.params.diagnostics;

    if (flags.symbols) {
      transcript.documentSymbols = await queryWithRetry(client, "textDocument/documentSymbol", {
        textDocument: { uri: docUri },
      });
    }
    if (flags.hover) {
      transcript.hover = await queryWithRetry(client, "textDocument/hover", {
        textDocument: { uri: docUri },
        position: parseLineCol(flags.hover, "--hover"),
      });
    }
    if (flags.definition) {
      transcript.definition = await queryWithRetry(client, "textDocument/definition", {
        textDocument: { uri: docUri },
        position: parseLineCol(flags.definition, "--definition"),
      });
    }
    if (flags["break-text"] !== undefined) {
      const c2 = client.cursor();
      client.notify("textDocument/didChange", {
        textDocument: { uri: docUri, version: 2 },
        contentChanges: [{ text: flags["break-text"] }],
      });
      const diagBroken = await client.waitNotification(
        c2,
        (n) =>
          n.method === "textDocument/publishDiagnostics" &&
          n.params?.uri === docUri &&
          n.params?.version === 2,
        "publishDiagnostics v2 (broken overlay)",
      );
      transcript.brokenDiagnostics = diagBroken.params.diagnostics;
      if (!Array.isArray(transcript.brokenDiagnostics) || transcript.brokenDiagnostics.length === 0) {
        ok = false;
      }

      const c3 = client.cursor();
      client.notify("textDocument/didChange", {
        textDocument: { uri: docUri, version: 3 },
        contentChanges: [{ text: originalText }],
      });
      const diagRestored = await client.waitNotification(
        c3,
        (n) =>
          n.method === "textDocument/publishDiagnostics" &&
          n.params?.uri === docUri &&
          n.params?.version === 3,
        "publishDiagnostics v3 (restored overlay)",
      );
      transcript.restoredDiagnostics = diagRestored.params.diagnostics;
      if (!Array.isArray(transcript.restoredDiagnostics) || transcript.restoredDiagnostics.length !== 0) {
        ok = false;
      }
    }
  } finally {
    const shutdownInfo = await client.close();
    transcript.exitCode = shutdownInfo.exitCode;
    transcript.stderr = shutdownInfo.stderr;
    if (shutdownInfo.exitCode !== 0) {
      ok = false;
    }
  }

  const diskPreserved = fs.readFileSync(filePath).equals(originalBytes);
  const createdLspCache = fs.existsSync(path.join(wsDir, ".zeo-cache"));
  if (!diskPreserved || createdLspCache) {
    ok = false;
  }

  const summary = {
    runId: state.runId,
    feature: flags.feature,
    entry: flags.entry,
    step: flags.step,
    kind: "lsp",
    workspace: wsDir,
    file: filePath,
    diskPreserved,
    createdLspCache,
    ok,
    transcript,
  };
  const { metaFile } = writeEvidence(state, flags.feature, flags.step, summary);
  console.log(
    JSON.stringify(
      {
        ok,
        evidence: path.relative(REPO_ROOT, metaFile),
        serverInfo: transcript.serverInfo,
        openDiagnosticsCount: transcript.openDiagnostics?.length ?? null,
        documentSymbolsCount: Array.isArray(transcript.documentSymbols)
          ? transcript.documentSymbols.length
          : null,
        hoverFound: transcript.hover !== undefined ? transcript.hover !== null : null,
        definitionFound: transcript.definition !== undefined ? transcript.definition !== null : null,
        brokenDiagnosticsCount: transcript.brokenDiagnostics?.length ?? null,
        restoredDiagnosticsCount: transcript.restoredDiagnostics?.length ?? null,
        diskPreserved,
        createdLspCache,
        exitCode: transcript.exitCode,
      },
      null,
      2,
    ),
  );
  process.exit(ok ? 0 : 1);
}

function cmdCleanup(argv) {
  const { opts, trailing } = splitDoubleDash(argv);
  if (trailing.length > 0) {
    fail("cleanup does not take trailing arguments");
  }
  const flags = parseFlags(opts);
  const runId = validateId(flags.run, "run id");
  const runDir = path.join(RUNS_ROOT, runId);
  const evidenceDir = path.join(EVIDENCE_ROOT, runId);
  const file = statePathFor(runId);

  const killedPids = [];
  if (fs.existsSync(file)) {
    const state = JSON.parse(fs.readFileSync(file, "utf8"));
    for (const pid of state.pids ?? []) {
      try {
        process.kill(pid, 0);
        process.kill(pid, "SIGTERM");
        killedPids.push(pid);
      } catch {
        // already exited
      }
    }
  }

  fs.rmSync(runDir, { recursive: true, force: true });
  const runDirRemoved = !fs.existsSync(runDir);
  const evidenceFiles = walkFiles(evidenceDir);
  const ok = runDirRemoved && fs.existsSync(evidenceDir);

  console.log(
    JSON.stringify(
      {
        ok,
        runId,
        killedPids,
        runDirRemoved,
        evidenceDir: path.relative(REPO_ROOT, evidenceDir),
        evidenceFileCount: evidenceFiles.length,
      },
      null,
      2,
    ),
  );
  process.exit(ok ? 0 : 1);
}

async function main() {
  const [, , subcommand, ...rest] = process.argv;
  if (!subcommand || subcommand === "--help" || subcommand === "-h") {
    console.log(usage());
    process.exit(0);
  }
  switch (subcommand) {
    case "launch":
      cmdLaunch(rest);
      break;
    case "doctor":
      cmdDoctor(rest);
      break;
    case "cli":
      cmdCliOrExec("cli", rest);
      break;
    case "exec":
      cmdCliOrExec("exec", rest);
      break;
    case "inspect-cache":
      cmdInspectCache(rest);
      break;
    case "lsp":
      await cmdLsp(rest);
      break;
    case "cleanup":
      cmdCleanup(rest);
      break;
    default:
      fail(`unknown subcommand '${subcommand}'\n\n${usage()}`);
  }
}

main().catch((err) => fail(err?.stack || err?.message || String(err)));
