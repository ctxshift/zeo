import assert from "node:assert/strict";
import { describe } from "./harness.ts";

export function required<T>(value: T | undefined, message = "expected a value"): T {
    assert.notEqual(value, undefined, message);
    return value as T;
}

export function array(value: unknown, message = describe(value)): any[] {
    assert.ok(Array.isArray(value), `expected an array: ${message}`);
    return value;
}

export function string(value: unknown): string {
    assert.equal(typeof value, "string", describe(value));
    return value as string;
}

export function integer(value: unknown): number {
    assert.ok(Number.isSafeInteger(value) && (value as number) >= 0, describe(value));
    return value as number;
}

export function isObject(value: unknown): boolean {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function arrayMatches(value: unknown, match: (value: any[]) => boolean) {
    return Array.isArray(value) && match(value);
}

export function stringMatches(value: unknown, match: (value: string) => boolean) {
    return typeof value === "string" && match(value);
}

export function index(value: number, message = "expected a match") {
    assert.ok(value >= 0, message);
    return value;
}

export function offset(text: string, marker: string) {
    return index(text.indexOf(marker), `missing marker ${JSON.stringify(marker)}`);
}

export function lastOffset(text: string, marker: string) {
    return index(text.lastIndexOf(marker), `missing marker ${JSON.stringify(marker)}`);
}

export function mapOffset<T>(text: string, marker: string, map: (offset: number) => T) {
    const found = text.indexOf(marker);
    return found < 0 ? undefined : map(found);
}

export function findMap<T, U>(values: T[], map: (value: T) => U | undefined): U | undefined {
    for (const value of values) {
        const result = map(value);
        if (result !== undefined) return result;
    }
}

export function range(start: number, end: number) {
    return Array.from({ length: end - start }, (_, i) => start + i);
}

export function chunks<T>(values: T[], size: number) {
    assert.equal(values.length % size, 0, "expected complete semantic tokens");
    return range(0, values.length / size).map((i) => values.slice(i * size, (i + 1) * size));
}

export function zip<T, U>(left: T[], right: U[]): [T, U][] {
    return left.slice(0, right.length).map((value, i) => [value, right[i]]);
}
