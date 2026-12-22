import { renameSync, rmdirSync } from "node:fs";
import { basename, dirname, join, posix } from "node:path";
import { archive, inventory, safeMember } from "./archive.ts";
import { sources } from "./bootstrap-host-io.ts";
import { copyPayload, HOSTS, publishedPackage, SOURCE_PATHS, type SnapshotIndex } from "./bootstrap-snapshot.ts";
import {
    checked, command, copy, digest, direct, entry, isFile, json, match, mkdir, parents, require,
    ROOT, saveSorted, sha, toml, withTemp, write, type Inventory, type Lock, type PackageManifest,
} from "./common.ts";

const GIT = ["git", "--no-replace-objects", "-c", "core.autocrlf=false"];
const SUPPORT = "scripts/self-hosted-release";
const WASI_WIT_PINS = {
    "assets/wasi-wit-0.3.0.tar.gz": "596182ecd79311c8d010389b78b0253d54bee596254002df504ea5cf0124b894",
    "assets/wasi-wit-0.3.1.tar.gz": "319d0eacc2d7abb8d5ccc44ac0e5c0d1ea0ebd8098ec83569aced46dbf9eb3e8",
};
export const SOURCE = [...SOURCE_PATHS, ...Object.keys(WASI_WIT_PINS), "verification/lean/lean-toolchain",
    "verification/lean/Zeo.lean", "verification/lean/Zeo", "examples/verified-occupancy",
    "tests/fixtures/compiler-prerequisites/package.toml", "tests/fixtures/compiler-prerequisites/package.lock"];
const BOOTSTRAP = ["docs/bootstrap-snapshot-v1.json", "scripts/bootstrap-release/verify.cmake", "scripts/bootstrap-release/toolchain.cmake"];

export function copyRevisionSources(revision: string, root: string, scopes = [SUPPORT, ...BOOTSTRAP, ...SOURCE]) {
    const git = { cwd: ROOT };
    const listing = checked([...GIT, "ls-tree", "-r", "-z", "--full-tree", revision, "--", ...scopes], git);
    const entries = new Map<string, string>();
    for (const record of listing.toString("utf8").split("\0").filter(Boolean)) {
        const [meta, path] = record.split("\t");
        const [mode, kind, oid] = meta.split(" ");
        require(kind === "blob" && (mode === "100644" || mode === "100755") && path &&
            /^[0-9a-f]{40,64}$/.test(oid), "Unsupported source tree entry: " + path);
        safeMember(path);
        require(!entries.has(path), "Duplicate source tree entry: " + path);
        entries.set(path, oid);
    }
    for (const scope of scopes) {
        require([...entries.keys()].some(path => path === scope || path.startsWith(scope + "/")),
            "Missing source tree input: " + scope);
    }

    // Read the Git objects directly, because archive attributes can hide or rewrite inputs.
    const objects = checked([...GIT, "cat-file", "--batch"], { ...git, input: [...entries.values()].join("\n") + "\n" });
    const expected: Inventory = Object.create(null);
    let offset = 0;
    for (const [path, oid] of entries) {
        const end = objects.indexOf(10, offset);
        require(end >= offset, "Invalid source blob: " + path);
        const [hash, kind, length] = objects.toString("ascii", offset, end).split(" ");
        require(hash === oid && kind === "blob" && /^\d+$/.test(length), "Invalid source blob: " + path);
        const start = end + 1;
        const size = Number(length);
        offset = start + size + 1;
        require(Number.isSafeInteger(size) && offset <= objects.length && objects[offset - 1] === 10,
            "Truncated source blob: " + path);
        const data = objects.subarray(start, start + size);
        const destination = join(root, path);
        parents(dirname(destination));
        write(destination, data, { flag: "wx" });
        expected[path] = sha(data);
        for (let parent = posix.dirname(path); parent !== "."; parent = posix.dirname(parent)) expected[parent] = "directory";
    }
    require(offset === objects.length, "Unexpected extra Git source blobs");
    match(inventory(root), expected);
}

export function bundle(args: { revision: string; host: string; stage0: string; cache: string; out: string }) {
    const revision = checked([...GIT, "rev-parse", "--verify", "--end-of-options", `${args.revision}^{commit}`],
        { cwd: ROOT }).toString().trim();
    parents(args.out);
    const name = `zeo-self-hosted-source-${args.host}-${revision.slice(0, 12)}.tar`;
    const artifact = join(args.out, name);
    withTemp(".package-", tmp => {
        const root = join(tmp, "payload");
        mkdir(root);
        copyRevisionSources(revision, root);
        for (const [path, pinned] of Object.entries(WASI_WIT_PINS)) {
            require(digest(join(root, path)) === pinned, "WASI WIT pin mismatch: " + path);
        }
        renameSync(join(root, SUPPORT), join(root, "release"));
        renameSync(join(root, BOOTSTRAP[0]), join(root, "index.json"));
        for (const path of BOOTSTRAP.slice(1)) renameSync(join(root, path), join(root, "release", basename(path)));
        for (const path of ["docs", "scripts/bootstrap-release", "scripts"]) rmdirSync(join(root, path));
        const index = json<SnapshotIndex>(join(root, "index.json"));
        const frozen = index.hosts[args.host].archive_sha256;
        require(digest(args.stage0) === frozen, "Expected the indexed v1 archive");
        copy(args.stage0, join(root, "snapshot.tar"));
        require(digest(join(root, "snapshot.tar")) === frozen, "Stage 0 changed during copy");

        const lock = join(root, "compiler/package.lock");
        const packages: string[] = [];
        for (const pkg of toml<Lock>(lock).packages) {
            if (pkg.source === "path" && pkg.path === ".") {
                packages.push("compiler");
                continue;
            }
            require(pkg.source === "registry:zeo", "Unsupported package source: " + pkg.source);
            const cachePath = `zeo/${pkg.name}/${pkg.version}`;
            safeMember(cachePath);
            const path = "packages/" + cachePath;
            const cached = join(args.cache, cachePath);
            const { payload } = publishedPackage(cached, pkg);
            copyPayload(cached, join(root, path), payload);
            publishedPackage(join(root, path), pkg);
            for (const license of ["LICENSE", "NOTICE", "README.md"]) {
                if (isFile(join(cached, license))) copy(join(cached, license), join(root, path, license));
            }
            packages.push(path);
        }

        const nativeSources = packages.flatMap(pkg => {
            const manifest = toml<PackageManifest>(join(root, pkg, "package.toml"));
            return sources(manifest, args.host, pkg).map(name => {
                const path = `${pkg}/${name}`;
                safeMember(path);
                require(isFile(join(root, path)), "Missing native input: " + path);
                return path;
            });
        });
        saveSorted(join(root, "distribution.json"), {
            format: 1, revision, host: args.host, stage0_sha256: frozen,
            lock_sha256: digest(lock), native_sources: nativeSources, payload: inventory(root),
        });
        archive(root, artifact);
    }, args.out);
    const receipt = `${digest(artifact)}  ${name}\n`;
    write(artifact + ".sha256", receipt);
    process.stdout.write(receipt);
}

export const main = entry("package-self-hosted-release", "--revision REV --host HOST --stage0 FILE --cache DIR --out DIR", args => {
    const options = command(args, ["revision", "host", "stage0", "cache", "out"]);
    require(Object.hasOwn(HOSTS, options.host), "Unsupported snapshot host: " + options.host);
    bundle(options);
});
direct(import.meta, main);
