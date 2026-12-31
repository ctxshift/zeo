import { readdirSync } from "node:fs";
import { join, relative } from "node:path";
import { checkedIn, root } from "./support.ts";

export const codes = [
    "E0001", "E0201", "E0202", "E0203", "E0204", "E0205", "E0301", "E0302", "E9000", "EDEV",
    "ETOOL", "W0001", "W0002",
];

function argumentAt(input: string, argument: number): string | undefined {
    if (argument === 0) return input;
    let depth = 0;
    let quoted = false;
    let escaped = false;
    for (let index = 0; index < input.length; index++) {
        const char = input[index];
        if (quoted) {
            if (escaped) escaped = false;
            else if (char === "\\") escaped = true;
            else if (char === '"') quoted = false;
        } else if (char === '"') {
            quoted = true;
        } else if ("([{".includes(char)) {
            depth++;
        } else if (")]}".includes(char)) {
            if (depth === 0) return;
            depth--;
        } else if (char === "," && depth === 0 && --argument === 0) {
            return input.slice(index + 1);
        }
    }
}

export function emittedCodes(source: string): Set<string> {
    const found = new Set<string>();
    const record = (code: string | undefined) => {
        if (code && /^[EW][A-Z0-9]{3,}$/.test(code)) found.add(code);
    };

    for (const [marker, argument] of [
        [".code(", 0], [".default_code(", 0], [".unwrap_or(", 0], ["Report::warning(", 4],
        ["warning(", 1], ["at_span(", 1], ["coded(", 0], ["code:", 0], ["=>", 0],
    ] as const) {
        for (let offset = source.indexOf(marker); offset !== -1; offset = source.indexOf(marker, offset + marker.length)) {
            const argumentText = argumentAt(source.slice(offset + marker.length), argument);
            record(argumentText && /^\s*"([^"]*)"/.exec(argumentText)?.[1]);
        }
    }

    // The LSP fallback writes its code into a JSON string. Zeo also selects
    // diagnostic codes with string-valued branches in the resolver and checker.
    for (const match of source.matchAll(/\\"code\\":\\"([^"\\]+)\\"|\{\s*"([EW][A-Z0-9]{3,})"\s*\}/g)) {
        record(match[1] ?? match[2]);
    }
    return found;
}

export function compilerEmittedCodes(): Set<string> {
    const found = new Set<string>();
    const sourceRoot = "compiler/src";
    for (const entry of readdirSync(join(root, sourceRoot), { recursive: true, withFileTypes: true })) {
        if (!entry.isFile() || !entry.name.endsWith(".zeo")) continue;
        const path = relative(root, join(entry.parentPath, entry.name)).replaceAll("\\", "/");
        if (path === "compiler/src/diagnostic/catalog.zeo") continue;
        for (const code of emittedCodes(checkedIn(path))) found.add(code);
    }
    return found;
}
