import { join, dirname } from "node:path";
import { archive, extractTar, inventory, memberData, readTar } from "./archive.ts";
import { INDEX, replaceOnce, type SnapshotIndex, type SnapshotRecord } from "./bootstrap-snapshot.ts";
import {
    bytes, command, copy, digest, direct, entry, json, mkdir, normalized, parents, require,
    SCRIPTS, sha, sortedJson, withTemp, write,
} from "./common.ts";

const KIT = join(SCRIPTS, "bootstrap-release");
const SUPPORT = ["README.md", "verify.cmake", "receipt.cmake", "toolchain.cmake", "driver/package.toml",
    "driver/package.lock", "driver/src/driver/main.zeo", "native/CMakeLists.txt"];

export function packageRelease(source: string, out: string) {
    const index = json<SnapshotIndex>(INDEX);
    const checksum = digest(source);
    const hosts = Object.keys(index.hosts).filter(host => index.hosts[host].archive_sha256 === checksum);
    require(hosts.length === 1, "Archive does not match the v1 snapshot index");
    const [host] = hosts;
    const name = `zeo-bootstrap-release-v1-${host}-${index.source_revision.slice(0, 12)}.tar`;
    const artifact = join(out, name);
    withTemp("zeo-bootstrap-release-", tmp => {
        const root = join(tmp, "kit");
        mkdir(root);
        write(join(root, "index.json"), normalized(bytes(INDEX)));
        for (const path of SUPPORT) {
            const destination = join(root, path);
            parents(dirname(destination));
            write(destination, normalized(bytes(join(KIT, path))));
        }
        const snapshot = readTar(bytes(source));
        const manifest = memberData(snapshot, "snapshot.json");
        require(sha(manifest) === index.hosts[host].manifest_sha256, "Altered v1 snapshot manifest");
        const { dependencies: { libuv: uv } } = JSON.parse(manifest.toString()) as SnapshotRecord;
        const libuvSource = memberData(snapshot, uv.archive);
        require(sha(libuvSource) === uv.sha256, "Altered libuv source archive");
        const uvRoot = join(tmp, "uv");
        extractTar(libuvSource, uvRoot);
        const libuv = inventory(join(uvRoot, "libuv-" + uv.commit));
        for (const [notice, checksum] of Object.entries(uv.notice_digests)) {
            require(libuv[notice] === checksum, "Altered libuv notice: " + notice);
        }
        const encoded = sortedJson({ support: inventory(root), libuv }, 2) + "\n";
        write(join(root, "kit-inputs.json"), encoded);
        const template = normalized(bytes(join(KIT, "bootstrap.cmake"))).toString("utf8");
        write(join(root, "bootstrap.cmake"), replaceOnce(template, "@KIT_INPUTS_SHA256@", sha(encoded)));
        copy(source, join(root, "snapshot.tar"));
        require(digest(join(root, "snapshot.tar")) === checksum, "Snapshot archive changed during assembly");
        parents(out);
        archive(root, artifact);
    });
    const receipt = `${digest(artifact)}  ${name}\n`;
    write(artifact + ".sha256", receipt);
    process.stdout.write(receipt);
}

export const main = entry("package-bootstrap-release", "--archive FILE --out DIR", args => {
    const options = command(args, ["archive", "out"]);
    packageRelease(options.archive, options.out);
});
direct(import.meta, main);
