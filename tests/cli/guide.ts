import assert from "node:assert/strict";
import { existsSync, readdirSync } from "node:fs";
import { checkedIn, commandNames, commandRows, excludes, failure, includes, lines, report, root, success } from "./support.ts";
import type { Context, Suite } from "./support.ts";

const topics = [
    "overview", "list", "core", "std", "ownership", "errors", "memory", "packages",
    "testing", "ffi", "wasm", "verification", "cli",
];

const builtinTypes = [
    "Option", "Result", "SmallCString", "AllocError", "TextError", "IoError", "NetError", "Order", "Ordering",
    "Cancelled", "Callback", "RawPtr", "HashMap", "Closure", "View", "ViewMut", "OwnedView", "Copy", "Eq", "Ord",
    "AsyncTask", "Text", "OwnedString", "CString", "FixedAllocator", "HeapAllocator", "Buffer", "UninitBuffer",
    "Slice", "SliceMut", "Lease", "LeaseMut", "RawPointer", "SendRawPtr", "Arena", "Region", "ExecBuffer",
    "OwnerStorage", "OwnerArena", "OwnerRegion", "VacantSlot", "RegionOwner", "VectorStorage", "AtomicBool",
    "AtomicI32", "AtomicU32", "AtomicUsize", "AtomicI64", "AtomicU64", "CellI32", "Mutex", "RwLock", "Condvar",
    "Thread", "File", "MappedFile", "DynLib", "TcpListener", "TcpStream", "UdpSocket", "Task", "TaskStorage",
    "RunningTask", "CpuStorage", "CpuTask", "CancelSource", "CancelToken", "MutexGuard", "RwReadGuard",
    "RwWriteGuard", "SpinLock", "SpinGuard", "Arc", "JoinHandle", "ScopedThread",
];

type Topic = { name: string; title: string; summary: string };
type Command = { name: string; summary_usage: string; summary: string; category: string };
type Guide = {
    version: string; language_surface: string; topic: string; body: string; bytes: number;
    title: string; summary: string; topics: Topic[]; commands: Command[];
};

function guideJson(zeo: Context["zeo"], topic: string): Guide {
    return report(zeo(["guide", topic, "--format=json"]));
}

export const guide: Suite = {
    guide_topics_have_consistent_human_and_json_output({ zeo }) {
        const build = lines(success(zeo(["--build-info"])));
        assert.ok(build[0].startsWith("zeo "));
        const version = build[0].slice("zeo ".length);
        const surface = build.find(line => line.startsWith("language surface: "));
        assert.ok(surface);
        assert.equal(success(zeo(["guide"])), success(zeo(["guide", "overview"])));

        for (const topic of topics) {
            const human = success(zeo(["guide", topic]));
            const guide = guideJson(zeo, topic);
            assert.equal(guide.version, version, topic);
            assert.equal(guide.language_surface, surface.slice("language surface: ".length), topic);
            assert.equal(guide.topic, topic);
            assert.equal(guide.body, human, topic);
            assert.equal(guide.bytes, Buffer.byteLength(human), topic);
            assert.equal(typeof guide.title, "string", topic);
            assert.ok(human.startsWith(guide.title), topic);
            assert.equal(typeof guide.summary, "string", topic);
            assert.notEqual(guide.summary, "", topic);
            if (!["list", "core", "std"].includes(topic)) assert.ok(Buffer.byteLength(human) <= 4096, topic);

            assert.ok(Array.isArray(guide.topics), topic);
            if (topic === "list") {
                assert.deepEqual(guide.topics.map(entry => entry.name), topics);
                for (const entry of guide.topics) {
                    for (const field of ["name", "title", "summary"] as const) {
                        assert.equal(typeof entry[field], "string");
                        includes(human, entry[field]);
                    }
                }
            } else {
                assert.deepEqual(guide.topics, []);
            }
            assert.ok(Array.isArray(guide.commands), topic);
            assert.equal(guide.commands.length === 0, !["overview", "cli"].includes(topic), topic);
        }
    },

    core_guide_matches_the_live_editor_vocabulary({ zeo }) {
        const core = success(zeo(["guide", "core"]));
        const lexer = checkedIn("compiler/src/lexer/scanner.zeo");
        const reserved = /const reserved: \[Slice; KEYWORD_COUNT\] = \[([^\]]+)\]/.exec(lexer)?.[1];
        assert.ok(reserved, "lexer has no reserved keyword list");
        const keywords = [...reserved.matchAll(/b"(\w+)"/g)].map(match => match[1]);
        assert.ok(keywords.length);
        assert.ok(lines(core).includes(`Reserved keywords: ${keywords.join(", ")}`));
        assert.ok(lines(core).includes(`Built-in types: ${builtinTypes.join(", ")}`));

        const editor = checkedIn("compiler/src/lsp/std_namespace.zeo");
        const signatures = [...editor.matchAll(/Option\.Some\("(comptime fn [^"]+)"\)/g)].map(match => match[1]);
        assert.ok(signatures.length, "editor has no comptime signatures");
        const documented = lines(core).map(line => line.trim()).filter(line => line.startsWith("comptime fn "));
        assert.deepEqual(documented, signatures);
        for (const name of ["std-mem.zeo", "std-text.zeo", "std-ffi.zeo"]) {
            includes(core, `${name}\n${checkedIn(`assets/${name}`)}`, name);
        }
        for (const module of ["text", "bytes", "vector", "string_builder", "fmt", "decimal", "json_writer"]) includes(core, `core.${module}`);
        excludes(core, "core.slice");
        includes(core, "Use core.mem for slice operations such as subslice.");
    },

    std_guide_describes_modules_and_dependency_commands({ zeo }) {
        const std = success(zeo(["guide", "std"]));
        for (const module of ["console", "file", "fs", "io", "env", "os", "net", "sync", "time", "process"]) includes(std, `std.${module}`);
        for (const term of ["[dependencies]", "zeo fetch", "zeo lock", "--locked", "offline"]) includes(std, term);
    },

    overview_example_typechecks_and_runs_its_test_without_dependencies({ zeo, write, path }) {
        const overview = success(zeo(["guide"]));
        for (const [language, destination] of [["toml", "package.toml"], ["zeo", "src/app/main.zeo"]]) {
            const opening = `\`\`\`${language}\n`;
            const start = overview.indexOf(opening);
            assert.ok(start >= 0, `missing ${language} example`);
            const end = overview.indexOf("\n```", start + opening.length);
            assert.ok(end >= 0, `missing closing fence for ${language} example`);
            write(destination, overview.slice(start + opening.length, end));
        }
        success(zeo(["check", "--package-cache", "empty-cache"]));
        const tests = success(zeo(["test", "--package-cache", "empty-cache"]));
        includes(tests, "twice doubles an integer");
        includes(tests, "1 passed; 0 failed");
        assert.ok(!existsSync(path("empty-cache")));
    },

    cli_guide_matches_the_commands_and_help_dispatch({ zeo }) {
        const top = success(zeo(["--help"]));
        const cli = guideJson(zeo, "cli");
        const overview = guideJson(zeo, "overview");
        assert.deepEqual(cli.commands.map(entry => entry.name), commandNames);
        const explain = cli.commands.find(entry => entry.name === "explain");
        assert.ok(explain);
        assert.equal(explain.summary_usage, "explain CODE|--list");
        assert.equal(explain.category, "reference");
        const expected = cli.commands.map(({ name, summary_usage: usage, summary, category }) => {
            assert.equal(usage.split(/\s+/)[0], name);
            assert.equal(typeof summary, "string");
            assert.equal(typeof category, "string");
            assert.notEqual(category, "");
            const help = success(zeo([name, "--help"]));
            assert.ok(help.startsWith(`zeo ${name}`), help);
            return `  ${usage.padEnd(21)} ${summary}`;
        });
        for (const text of [top, cli.body, overview.body]) assert.deepEqual(commandRows(text), expected);
        assert.deepEqual(overview.commands, cli.commands);
    },

    guide_accepts_both_format_spellings_and_reports_argument_errors({ zeo }) {
        const run = (args: string[]) => zeo(["guide", ...args]);
        const human = success(run([]));
        assert.equal(success(run(["--format=human"])), human);
        assert.equal(success(run(["--format", "human"])), human);
        assert.equal(success(run(["--format", "json", "list"])), success(run(["list", "--format=json"])));
        const help = success(run(["--help"]));
        assert.equal(success(run(["-h"])), help);
        assert.equal(success(run(["core", "--help"])), help);
        for (const [args, expected] of [
            [["missing"], "unknown guide topic 'missing'; run 'zeo guide list'"],
            [["--format=xml"], "expected guide format human or json"],
            [["--format="], "expected guide format human or json"],
            [["--format"], "--format requires a value"], [["--format", "--help"], "--format requires a value"],
            [["--format=json", "--format", "human"], "--format may only be specified once"],
            [["overview", "list"], "expected at most one guide topic"],
            [["--unknown"], "unknown guide option '--unknown'"],
            [["--diagnostic-format=json"], "unknown guide option '--diagnostic-format=json'"],
        ] as [string[], string][]) includes(failure(run(args)), expected, args.join(" "));
    },

    guide_runs_in_an_empty_directory_without_a_native_compiler({ zeo, cwd }) {
        for (const args of [["guide"], ["guide", "core"]]) {
            assert.equal(success(zeo(args, { env: { CC: "no-such-native-compiler" } })), success(zeo(args, { cwd: root })));
        }
        assert.deepEqual(readdirSync(cwd), []);
    },

    oversized_guide_format_is_reported_as_invalid_or_unreadable({ zeo }) {
        const error = failure(zeo(["guide", "--format", "x".repeat(4097)]));
        assert.match(error, /expected guide format human or json|could not read argument as UTF-8 within the argument size limit/);
    },

    rust_guide_exits_cleanly_when_stdout_is_closed:
        "exercises the reference executable's broken-pipe handling with a pre-closed OS pipe",
};
