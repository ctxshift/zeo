/* Single-threaded atomic elision: plain non-atomic loads, stores, fetch_add, and compare_exchange. */
#ifndef ZEO_MAYBE_UNUSED
#if defined(__GNUC__) || defined(__clang__)
#define ZEO_MAYBE_UNUSED __attribute__((unused))
#else
#define ZEO_MAYBE_UNUSED
#endif
#endif

typedef struct { uint8_t value; } zeo_atomic_bool;
typedef struct { int32_t value; } zeo_atomic_i32;
typedef struct { uint32_t value; } zeo_atomic_u32;
typedef struct { uintptr_t value; } zeo_atomic_usize;
typedef struct { int64_t value; } zeo_atomic_i64;
typedef struct { uint64_t value; } zeo_atomic_u64;

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_bool_load(const zeo_atomic_bool *cell, int order) {
    (void)order;
    return cell->value != 0;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_bool_store(const zeo_atomic_bool *cell, bool value, int order) {
    (void)order;
    ((zeo_atomic_bool *)cell)->value = value ? 1u : 0u;
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_bool_compare_exchange(
    const zeo_atomic_bool *cell,
    bool expected,
    bool desired,
    bool *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    bool prev = cell->value != 0;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_bool *)cell)->value = desired ? 1u : 0u;
        return true;
    }
    return false;
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_i32_load(const zeo_atomic_i32 *cell, int order) {
    (void)order;
    return cell->value;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_i32_store(const zeo_atomic_i32 *cell, int32_t value, int order) {
    (void)order;
    ((zeo_atomic_i32 *)cell)->value = value;
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_i32_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value, int order) {
    (void)order;
    int32_t prev = cell->value;
    ((zeo_atomic_i32 *)cell)->value = (int32_t)((uint32_t)prev + (uint32_t)value);
    return prev;
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_i32_compare_exchange(
    const zeo_atomic_i32 *cell,
    int32_t expected,
    int32_t desired,
    int32_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    int32_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_i32 *)cell)->value = desired;
        return true;
    }
    return false;
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_atomic_u32_load(const zeo_atomic_u32 *cell, int order) {
    (void)order;
    return cell->value;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_u32_store(const zeo_atomic_u32 *cell, uint32_t value, int order) {
    (void)order;
    ((zeo_atomic_u32 *)cell)->value = value;
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_atomic_u32_wrapping_fetch_add(const zeo_atomic_u32 *cell, uint32_t value, int order) {
    (void)order;
    uint32_t prev = cell->value;
    ((zeo_atomic_u32 *)cell)->value = prev + value;
    return prev;
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_u32_compare_exchange(
    const zeo_atomic_u32 *cell,
    uint32_t expected,
    uint32_t desired,
    uint32_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    uint32_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_u32 *)cell)->value = desired;
        return true;
    }
    return false;
}

ZEO_MAYBE_UNUSED static inline uintptr_t zeo_atomic_usize_load(const zeo_atomic_usize *cell, int order) {
    (void)order;
    return cell->value;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_usize_store(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    (void)order;
    ((zeo_atomic_usize *)cell)->value = value;
}

ZEO_MAYBE_UNUSED static inline uintptr_t zeo_atomic_usize_wrapping_fetch_add(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    (void)order;
    uintptr_t prev = cell->value;
    ((zeo_atomic_usize *)cell)->value = prev + value;
    return prev;
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_usize_compare_exchange(
    const zeo_atomic_usize *cell,
    uintptr_t expected,
    uintptr_t desired,
    uintptr_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    uintptr_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_usize *)cell)->value = desired;
        return true;
    }
    return false;
}

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_i64_load(const zeo_atomic_i64 *cell, int order) {
    (void)order;
    return cell->value;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_i64_store(const zeo_atomic_i64 *cell, int64_t value, int order) {
    (void)order;
    ((zeo_atomic_i64 *)cell)->value = value;
}

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_i64_wrapping_fetch_add(const zeo_atomic_i64 *cell, int64_t value, int order) {
    (void)order;
    int64_t prev = cell->value;
    ((zeo_atomic_i64 *)cell)->value = (int64_t)((uint64_t)prev + (uint64_t)value);
    return prev;
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_i64_compare_exchange(
    const zeo_atomic_i64 *cell,
    int64_t expected,
    int64_t desired,
    int64_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    int64_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_i64 *)cell)->value = desired;
        return true;
    }
    return false;
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_atomic_u64_load(const zeo_atomic_u64 *cell, int order) {
    (void)order;
    return cell->value;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_u64_store(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    (void)order;
    ((zeo_atomic_u64 *)cell)->value = value;
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_atomic_u64_wrapping_fetch_add(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    (void)order;
    uint64_t prev = cell->value;
    ((zeo_atomic_u64 *)cell)->value = prev + value;
    return prev;
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_u64_compare_exchange(
    const zeo_atomic_u64 *cell,
    uint64_t expected,
    uint64_t desired,
    uint64_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    uint64_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_u64 *)cell)->value = desired;
        return true;
    }
    return false;
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_load(const zeo_atomic_i32 *cell) {
    return zeo_atomic_i32_load(cell, 4);
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_store(const zeo_atomic_i32 *cell, int32_t value) {
    zeo_atomic_i32_store(cell, value, 4);
}

#if defined(__wasm__) && !defined(__wasi__)
ZEO_MAYBE_UNUSED static inline void zeo_spinlock_trap(void) { __builtin_trap(); }
#else
#include <stdio.h>
#include <stdlib.h>
ZEO_MAYBE_UNUSED static inline void zeo_spinlock_trap(void) {
    fputs("Zeo panic: recursive single-threaded SpinLock lock\n", stderr);
    fflush(stderr);
    _Exit(101);
}
#endif

ZEO_MAYBE_UNUSED static inline void zeo_spinlock_lock(const zeo_atomic_u32 *state) {
    if (state->value != 0u) {
        zeo_spinlock_trap();
    }
    ((zeo_atomic_u32 *)state)->value = 1u;
}

ZEO_MAYBE_UNUSED static inline bool zeo_spinlock_try_lock(const zeo_atomic_u32 *state) {
    if (state->value != 0u) {
        return false;
    }
    ((zeo_atomic_u32 *)state)->value = 1u;
    return true;
}

ZEO_MAYBE_UNUSED static inline void zeo_spinlock_unlock(const zeo_atomic_u32 *state) {
    ((zeo_atomic_u32 *)state)->value = 0u;
}
