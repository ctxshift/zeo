import { renameSync, unlinkSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";

function pathPattern(path: string): RegExp {
    const parts = path.replace(/[\\/]+$/, "").split(/[\\/]+/).map(RegExp.escape);
    return new RegExp(parts.join("[\\\\/]+") + "(?=[\\\\/]|$)", process.platform === "win32" ? "gi" : "g");
}

const checkout = pathPattern(resolve(import.meta.dirname, ".."));
const home = pathPattern(homedir());
const profileRoot = String.raw`(?:[a-z]:[\\/]+Users|/mnt/[a-z]/Users|/Users|/home)[\\/]+[^\\/;\s"']+`;
const oldCheckout = new RegExp(profileRoot + String.raw`[\\/]+source[\\/]+(?:chalk|zeo)(?=[\\/]|$)`, "gi");
const profile = new RegExp(profileRoot, "gi");
const programFiles = /[a-z]:[\\/]+Program Files( \(x86\))?(?=[\\/]|$)/gi;

export function portableText(text: string): string {
    return text.replace(checkout, "<repo>").replace(oldCheckout, "<repo>")
        .replace(home, "<home>").replace(profile, "<home>")
        .replace(programFiles, (_, x86) => x86 ? "<program-files-x86>" : "<program-files>");
}

function portable(value: unknown): unknown {
    if (typeof value === "string") return portableText(value);
    if (Array.isArray(value)) return value.map(portable);
    if (value !== null && typeof value === "object") {
        return Object.fromEntries(Object.entries(value).map(([key, item]) => [portableText(key), portable(item)]));
    }
    return value;
}

export function dumps(value: unknown): string {
    return JSON.stringify(portable(value), null, 2);
}

export function save(path: string, value: unknown, { flush = false } = {}): void {
    const temporary = path + ".checkpoint";
    writeFileSync(temporary, dumps(value) + "\n", { flag: "wx", flush });
    try {
        renameSync(temporary, path);
    } catch (error) {
        unlinkSync(temporary);
        throw error;
    }
}
