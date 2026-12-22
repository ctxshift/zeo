import { cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { join, relative, resolve, sep } from "node:path";
import { parseArgs } from "node:util";
import { root } from "./runtime.ts";

const skills = ["zeo-best-practices", "zeo-review", "zeo-port"];
const source = join(root, ".agents", "skills");

function validate(name: string) {
    const dir = join(source, name);
    const text = readFileSync(join(dir, "SKILL.md"), "utf8").replaceAll("\r\n", "\n");
    const lines = text.split("\n");
    const end = lines.indexOf("---", 1);
    if (end < 1 || lines[0] !== "---") throw Error(name + " has invalid frontmatter");
    if (lines.slice(1, end).join("\n").match(/^name:\s*(\S+)\s*$/m)?.[1] !== name ||
        !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name) || name.length > 64) throw Error("Invalid name for " + name);
    if (lines.length - end - 1 - Number(text.endsWith("\n")) > 500) throw Error(name + " exceeds 500 lines");
    const refs = join(dir, "references");
    const expected = existsSync(refs) ? readdirSync(refs).filter(p => p.endsWith(".md")).sort() : [];
    const mentioned = new Set(Array.from(text.matchAll(/references\/([\w.-]+\.md)/g), match => match[1]));
    if (expected.length !== mentioned.size || expected.some(p => !mentioned.has(p))) throw Error(name + " reference mismatch");
}

function files(dir: string) {
    return readdirSync(dir, {recursive: true, encoding: "utf8"}).filter(path => lstatSync(join(dir, path)).isFile()).sort();
}

export function manageSkills(action: string, args: string[]) {
    const {values} = parseArgs({args, options: {dest: {type: "string"}}});
    const dest = resolve(values.dest ?? join(homedir(), ".agents", "skills"));
    skills.forEach(validate);
    if (action === "sync") {
        mkdirSync(dest, {recursive: true});
        const rel = relative(realpathSync(source), realpathSync(dest));
        if (!rel || skills.includes(rel.split(sep)[0])) throw Error("Destination overlaps repository skills");
    }
    let failed = false;
    for (const name of skills) {
        const from = join(source, name);
        const to = join(dest, name);
        const paths = files(from);
        if (action === "sync") {
            rmSync(to, {recursive: true, force: true});
            cpSync(from, to, {recursive: true});
            console.log("SYNCED", name);
        } else if (!existsSync(to) || !lstatSync(to).isDirectory()) {
            console.error("MISSING", to);
            failed = true;
        } else {
            const copied = files(to);
            const ok = copied.length === paths.length && paths.every((file, i) =>
                file === copied[i] && readFileSync(join(from, file)).equals(readFileSync(join(to, file))));
            console.log(ok ? "OK" : "DRIFT", name);
            failed ||= !ok;
        }
    }
    return Number(failed);
}
