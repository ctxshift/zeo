import { createHash } from "node:crypto";
import { homedir } from "node:os";
import { repositoryRoot as root } from "../../benchmarks/src/shared/paths.ts";

export { root };

class ReportNumber {
    readonly value: number;
    readonly text: string;

    constructor(value: number, text: string) {
        this.value = value;
        this.text = text;
    }
}

export type Json = null | boolean | number | string | ReportNumber | Json[] | JsonObject;
export type JsonObject = { [key: string]: Json };

export function object(value: unknown, field: string): JsonObject {
    if (isObject(value)) return value;
    throw new Error(`expected an object for ${field}`);
}

export function isObject(value: unknown): value is JsonObject {
    return value !== null && typeof value === "object" &&
        (Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null);
}

export function entries(value: Json | undefined, field: string) {
    return Object.entries(object(value ?? {}, field));
}

export function list(value: Json | undefined, field: string): Json[] {
    if (value === undefined) return [];
    if (Array.isArray(value)) return value;
    throw new Error(`expected an array for ${field}`);
}

export function string(value: unknown, field: string): string {
    if (typeof value === "string") return value;
    throw new Error(`expected a string for ${field}`);
}

export function numberValue(value: unknown): unknown {
    return value instanceof ReportNumber ? value.value : value;
}

export function sha256(data: string | Buffer): string {
    return createHash("sha256").update(data).digest("hex");
}

// Python's JSON encoder distinguishes integers and floats even when they have
// the same value. Preserve that distinction for hashes made by older writers.
function pythonFloat(value: number): string {
    if (Object.is(value, -0)) return "-0.0";
    if (!Number.isFinite(value)) return value < 0 ? "-Infinity" : "Infinity";
    const [digits, exponent] = value.toExponential().split("e");
    const power = Number(exponent);
    if (power < -4 || power >= 16) {
        const sign = power < 0 ? "-" : "+";
        return `${digits}e${sign}${String(Math.abs(power)).padStart(2, "0")}`;
    }
    return Number.isInteger(value) ? `${value}.0` : String(value);
}

export function parseReport(text: string): JsonObject {
    const data: unknown = JSON.parse(text, (_, value: unknown, context?: { source: string }) => {
        if (typeof value !== "number" || !context) return value;
        if (/[.eE]/.test(context.source)) return new ReportNumber(value, pythonFloat(value));
        if (!Number.isSafeInteger(value)) return new ReportNumber(value, context.source);
        return value;
    });
    return object(data, "report");
}

// Compare Unicode code points, as Python sorts string keys. JSON.stringify on
// objects also reorders integer-like keys independently of insertion order.
export function compareText(left: string, right: string): number {
    const rightChars = right[Symbol.iterator]();
    for (const char of left) {
        const next = rightChars.next();
        if (next.done) return 1;
        const order = char.codePointAt(0)! - next.value.codePointAt(0)!;
        if (order) return order;
    }
    return rightChars.next().done ? 0 : -1;
}

export function reportJson(value: Json, { sort = false, indent = 0, ascii = true } = {}): string {
    function quote(text: string): string {
        const encoded = JSON.stringify(text);
        return ascii ? encoded.replace(/[\u007f-\uffff]/g, char =>
            `\\u${char.charCodeAt(0).toString(16).padStart(4, "0")}`) : encoded;
    }
    function encode(item: Json, level: number): string {
        if (item === undefined) throw new Error("missing value in benchmark report");
        if (typeof item === "string") return quote(item);
        if (item instanceof ReportNumber) return item.text;
        if (item === null || typeof item !== "object") return JSON.stringify(item);
        const array = Array.isArray(item);
        const contents = array ? item.map(value => encode(value, level + 1)) :
            (sort ? Object.keys(item).sort(compareText) : Object.keys(item)).map(key =>
                `${quote(key)}:${indent ? " " : ""}${encode(item[key], level + 1)}`);
        const [open, close] = array ? ["[", "]"] : ["{", "}"];
        if (!indent || contents.length === 0) return open + contents.join(",") + close;
        const padding = " ".repeat(indent * (level + 1));
        return `${open}\n${padding}${contents.join(`,\n${padding}`)}\n${" ".repeat(indent * level)}${close}`;
    }
    return encode(value, 0);
}

export function digest(value: Json): string {
    return sha256(reportJson(value, { sort: true }));
}

function pathPattern(path: string): RegExp {
    const pattern = path.replace(/[\\/]+$/, "").split(/[\\/]+/)
        .map(part => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("[\\\\/]+");
    return new RegExp(`${pattern}(?=[\\\\/]|$)`, process.platform === "win32" ? "gi" : "g");
}

const checkout = pathPattern(root);
const home = pathPattern(homedir());
const profileRoot = String.raw`(?:[a-z]:[\\/]+Users|/mnt/[a-z]/Users|/Users|/home)[\\/]+[^\\/;\s"']+`;
const oldCheckout = new RegExp(profileRoot + String.raw`[\\/]+source[\\/]+(?:chalk|zeo)(?=[\\/]|$)`, "gi");
const profile = new RegExp(profileRoot, "gi");

function portableText(text: string): string {
    return text.replace(checkout, "<repo>").replace(oldCheckout, "<repo>")
        .replace(home, "<home>").replace(profile, "<home>")
        .replace(/[a-z]:[\\/]+Program Files( \(x86\))?(?=[\\/]|$)/gi,
            (_, x86) => x86 ? "<program-files-x86>" : "<program-files>");
}

export function portable(value: Json): Json {
    if (typeof value === "string") return portableText(value);
    if (Array.isArray(value)) return value.map(portable);
    if (isObject(value)) return Object.fromEntries(Object.entries(value).map(([key, item]) =>
        [portableText(key), portable(item)]));
    return value;
}
