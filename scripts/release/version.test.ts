import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { root } from "../cli/runtime.ts";
import { sourceLspVersion } from "./evidence.ts";

test("release checks resolve the language server identity in both source layouts", () => {
    const version = sourceLspVersion(file => readFileSync(join(root, file)));
    const manifest = readFileSync(join(root, "Cargo.toml"), "utf8");
    assert.equal(version, manifest.split("[package]")[1].match(/^version = "([^"]+)"/m)?.[1]);
    const historical = Buffer.from('const VERSION: Text = "0.1.0";\r\n');
    assert.equal(sourceLspVersion(() => historical), "0.1.0");
    assert.throws(() => sourceLspVersion(() => Buffer.concat([historical, historical])), /no unique/);
    assert.throws(() => sourceLspVersion(() => Buffer.from("build_identity.VERSION")), /no unique/);
});
