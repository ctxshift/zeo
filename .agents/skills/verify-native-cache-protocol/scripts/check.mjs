#!/usr/bin/env node

import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const TLC_TOOL =
  "http:tla2tools[url=https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar,checksum=sha256:936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88]@1.7.4";
const JAVA_TOOL = "java@temurin-25";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const defaultSpec = path.resolve(scriptDir, "../spec/NativeCacheProtocol.tla");
const defaultConfig = path.resolve(scriptDir, "../spec/NativeCacheProtocol.cfg");

function parseArgs(argv) {
  const opts = { spec: defaultSpec, config: defaultConfig, invariant: null };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--spec" && argv[i + 1]) {
      opts.spec = path.resolve(argv[++i]);
    } else if (arg === "--config" && argv[i + 1]) {
      opts.config = path.resolve(argv[++i]);
    } else if (arg === "--invariant" && argv[i + 1]) {
      opts.invariant = argv[++i];
    } else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: node check.mjs [--spec FILE.tla] [--config FILE.cfg] [--invariant NAME]",
      );
      process.exit(0);
    } else {
      console.error(`Unknown argument: ${arg}`);
      process.exit(2);
    }
  }
  return opts;
}

function mise(args, cwd) {
  return spawnSync("mise", args, {
    cwd,
    encoding: "utf8",
    windowsHide: true,
    env: { ...process.env, MISE_CEILING_PATHS: cwd },
  });
}

function hasUsableJava(javaBin) {
  const probe = spawnSync(javaBin, ["-version"], {
    encoding: "utf8",
    windowsHide: true,
  });
  if (probe.status !== 0) return false;
  const text = `${probe.stdout ?? ""}\n${probe.stderr ?? ""}`;
  const match = text.match(/version "(\d+)(?:\.(\d+))?/);
  if (!match) return true;
  const major = Number(match[1]);
  return Number.isFinite(major) && major >= 11;
}

function resolveTlc(cwd) {
  let jar = process.env.TLA2TOOLS || "";
  let java = process.env.JAVA || "";

  if (!jar) {
    let where = mise(["where", TLC_TOOL], cwd);
    if (where.status !== 0) {
      const install = mise(["install", TLC_TOOL], cwd);
      if (install.status !== 0) {
        throw new Error(
          `Unable to resolve tla2tools.jar@1.7.4 via mise: ${install.stderr || install.stdout}`,
        );
      }
      where = mise(["where", TLC_TOOL], cwd);
    }
    jar = path.join(where.stdout.trim(), "tla2tools.jar");
  }
  if (!fs.existsSync(jar)) {
    throw new Error(`tla2tools.jar not found at ${jar}`);
  }

  if (!java) {
    if (hasUsableJava("java")) {
      java = "java";
    } else {
      let which = mise(["which", "java", "--tool", JAVA_TOOL], cwd);
      if (which.status !== 0) {
        const install = mise(["install", JAVA_TOOL], cwd);
        if (install.status !== 0) {
          throw new Error(
            `Java 11+ not on PATH and mise install ${JAVA_TOOL} failed: ${install.stderr || install.stdout}`,
          );
        }
        which = mise(["which", "java", "--tool", JAVA_TOOL], cwd);
      }
      java = which.stdout.trim();
    }
  }

  return { jar, java };
}

function buildTempConfig(baseConfigPath, invariantName, dir) {
  const raw = fs.readFileSync(baseConfigPath, "utf8");
  const baseLines = raw
    .split(/\r?\n/)
    .filter((line) => !/^\s*(?:INVARIANTS?|TypeOK|NoUnverifiedCacheReuse|SingleSnapshotOutput|SlotPdbMatchesOutput)\s*$/.test(line));
  const invariants = ["TypeOK", invariantName].filter(
    (item, idx, arr) => item && arr.indexOf(item) === idx,
  );
  const next = `${baseLines.join("\n").trimEnd()}\nINVARIANTS\n    ${invariants.join("\n    ")}\n`;
  const cfgPath = path.join(dir, "single-invariant.cfg");
  fs.writeFileSync(cfgPath, next, "utf8");
  return cfgPath;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const specDir = path.dirname(opts.spec);
  const { jar, java } = resolveTlc(specDir);
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "zeo-tlc-"));
  const metaDir = path.join(tempRoot, "states");
  fs.mkdirSync(metaDir, { recursive: true });

  try {
    const cfgPath = opts.invariant
      ? buildTempConfig(opts.config, opts.invariant, tempRoot)
      : opts.config;

    const specFile = path.basename(opts.spec);
    const cfgRelOrAbs = path.relative(specDir, cfgPath);

    const args = [
      "-XX:+UseParallelGC",
      "-cp",
      jar,
      "tlc2.TLC",
      "-metadir",
      metaDir,
      "-workers",
      "1",
      "-fp",
      "0",
      "-lncheck",
      "final",
      "-config",
      cfgRelOrAbs.startsWith("..") ? cfgPath : cfgRelOrAbs,
      specFile,
    ];

    const res = spawnSync(java, args, {
      cwd: specDir,
      encoding: "utf8",
      windowsHide: true,
    });
    if (res.stdout) process.stdout.write(res.stdout);
    if (res.stderr) process.stderr.write(res.stderr);
    if (res.error) {
      throw res.error;
    }
    process.exit(res.status ?? 1);
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

try {
  main();
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(2);
}
