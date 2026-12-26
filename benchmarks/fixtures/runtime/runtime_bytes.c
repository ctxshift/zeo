/* Build with an optimizing C11 compiler and run from any directory. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "../../../src/codegen/runtime/memory.c"
#include "../../../src/codegen/runtime/map.c"
#include "../../../src/codegen/runtime/byte_vectors.h"
#include "../../../src/codegen/runtime/search.c"

static inline bool zeo_capacity_fits(uintptr_t cap, uintptr_t pos, uintptr_t len) {
    return pos <= cap && len <= cap - pos;
}

/* Indirect calls keep the repeated lookups in the timed loop. */
static bool (*volatile equal_bytes)(zeo_slice, zeo_slice) = zeo_slices_equal;
static uint32_t (*volatile compare_bytes)(zeo_slice, zeo_slice) = zeo_slices_cmp;
static uintptr_t (*volatile hash_key)(const uint8_t *, uintptr_t) = zeo_map_hash_bytes;
static bool (*volatile equal_keys)(const uint8_t *, uintptr_t, const uint8_t *, uintptr_t) = zeo_map_bytes_eq;

static uintptr_t (*volatile index_of)(zeo_slice, zeo_slice) = zeo_index_of;

int main(void) {
    uint8_t a[16385], b[16385];
    const size_t sizes[] = {7, 8, 9, 23, 24, 25, 255, 256, 16383, 16384};
    zeo_slice empty = {NULL, 0};
    if (!equal_bytes(empty, empty) || compare_bytes(empty, empty) != 1 ||
        !equal_keys(NULL, 0, NULL, 0)) return 1;
    for (size_t k = 0; k < sizeof(sizes) / sizeof(sizes[0]); ++k) {
        size_t n = sizes[k], rounds = 64000000 / n;
        for (size_t i = 0; i <= n; ++i) a[i] = b[i] = (uint8_t)i;
        zeo_slice left = {a + 1, n}, right = {b + 1, n};
        a[n] = 0xff;
        b[n] = 0x7f;
        if (equal_bytes(left, right) || compare_bytes(left, right) != 2 ||
            compare_bytes(right, left) != 0) return 2;
        b[n] = a[n];
        zeo_slice prefix = {b + 1, n - 1};
        if (equal_keys(left.data, n, prefix.data, n - 1) ||
            compare_bytes(left, prefix) != 2 || compare_bytes(prefix, left) != 0) return 4;
        uintptr_t expected = hash_key(left.data, n);
        clock_t start = clock();
        for (size_t i = 0; i < rounds; ++i) {
            if (!equal_bytes(left, right) || compare_bytes(left, right) != 1 ||
                hash_key(right.data, n) != expected ||
                !equal_keys(left.data, n, right.data, n)) return 3;
        }
        printf("%zu bytes: %.2f ns per combined equality, ordering, hash and key equality\n", n,
            (double)(clock() - start) * 1e9 / CLOCKS_PER_SEC / rounds);
    }
    memset(a, 'a', sizeof(a));
    uint8_t pattern[128];
    memset(pattern, 'a', sizeof(pattern));
    for (size_t length = 2; length <= sizeof(pattern); length *= 2) {
        pattern[length - 1] = 'z';
        clock_t start = clock();
        for (int rep = 0; rep < 10000; ++rep) {
            if (index_of((zeo_slice){a, sizeof(a)}, (zeo_slice){pattern, length}) != UINTPTR_MAX) return 5;
        }
        printf("%zu-byte needle, repeated first byte: %.2f ns per miss\n", length,
            (double)(clock() - start) * 1e9 / CLOCKS_PER_SEC / 10000);
        pattern[length - 1] = 'a';
    }
    return 0;
}
