/* All concurrent accesses use these explicit-ordering atomic operations.
   Construction/movement occur only with exclusive ownership of the storage. */
#if defined(_MSC_VER) && (defined(_M_IX86) || defined(_M_X64) || defined(_M_ARM64))
#include <intrin.h>
typedef struct { long value; } zeo_atomic_i32;
typedef struct { int64_t value; } zeo_atomic_i64;
typedef struct { uint64_t value; } zeo_atomic_u64;
#if defined(_WIN64)
typedef struct { uint64_t value; } zeo_atomic_usize;
#else
typedef struct { uint32_t value; } zeo_atomic_usize;
#endif
_Static_assert(sizeof(long) == 4, "32-bit interlocked storage required");
_Static_assert(sizeof(__int64) == 8, "64-bit interlocked storage required");

static inline int32_t zeo_atomic_i32_load(const zeo_atomic_i32 *cell, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        return *(const volatile int32_t *)&cell->value;
    }
    if (order == 1) {
        int32_t value = *(const volatile int32_t *)&cell->value;
        _ReadWriteBarrier();
        return value;
    }
#endif
    return (int32_t)_InterlockedCompareExchange((volatile long *)&cell->value, 0, 0);
}

static inline void zeo_atomic_i32_store(const zeo_atomic_i32 *cell, int32_t value, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        *(volatile int32_t *)&cell->value = value;
        return;
    }
    if (order == 2) {
        _ReadWriteBarrier();
        *(volatile int32_t *)&cell->value = value;
        return;
    }
#endif
    (void)order;
    (void)_InterlockedExchange((volatile long *)&cell->value, (long)value);
}

static inline int32_t zeo_atomic_i32_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value, int order) {
    (void)order;
    return (int32_t)_InterlockedExchangeAdd((volatile long *)&cell->value, (long)value);
}

static inline bool zeo_atomic_i32_compare_exchange(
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
    int32_t prev = (int32_t)_InterlockedCompareExchange((volatile long *)&cell->value, (long)desired, (long)expected);
    *out = prev;
    return prev == expected;
}

static inline int64_t zeo_atomic_i64_load(const zeo_atomic_i64 *cell, int order) {
#if defined(_M_X64)
    if (order == 0) {
        return *(const volatile int64_t *)&cell->value;
    }
    if (order == 1) {
        int64_t value = *(const volatile int64_t *)&cell->value;
        _ReadWriteBarrier();
        return value;
    }
#endif
    (void)order;
    return (int64_t)_InterlockedCompareExchange64((volatile __int64 *)&cell->value, 0, 0);
}

static inline void zeo_atomic_i64_store(const zeo_atomic_i64 *cell, int64_t value, int order) {
#if defined(_M_X64)
    if (order == 0) {
        *(volatile int64_t *)&cell->value = value;
        return;
    }
    if (order == 2) {
        _ReadWriteBarrier();
        *(volatile int64_t *)&cell->value = value;
        return;
    }
#endif
    (void)order;
#if defined(_M_X64) || defined(_M_ARM64)
    (void)_InterlockedExchange64((volatile __int64 *)&cell->value, (__int64)value);
#else
    __int64 cur = _InterlockedCompareExchange64((volatile __int64 *)&cell->value, 0, 0);
    for (;;) {
        __int64 prev = _InterlockedCompareExchange64((volatile __int64 *)&cell->value, (__int64)value, cur);
        if (prev == cur) break;
        cur = prev;
    }
#endif
}

static inline int64_t zeo_atomic_i64_wrapping_fetch_add(const zeo_atomic_i64 *cell, int64_t value, int order) {
    (void)order;
#if defined(_M_X64) || defined(_M_ARM64)
    return (int64_t)_InterlockedExchangeAdd64((volatile __int64 *)&cell->value, (__int64)value);
#else
    __int64 cur = _InterlockedCompareExchange64((volatile __int64 *)&cell->value, 0, 0);
    for (;;) {
        __int64 next = (__int64)((uint64_t)cur + (uint64_t)value);
        __int64 prev = _InterlockedCompareExchange64((volatile __int64 *)&cell->value, next, cur);
        if (prev == cur) return (int64_t)prev;
        cur = prev;
    }
#endif
}

static inline bool zeo_atomic_i64_compare_exchange(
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
    int64_t prev = (int64_t)_InterlockedCompareExchange64((volatile __int64 *)&cell->value, (__int64)desired, (__int64)expected);
    *out = prev;
    return prev == expected;
}

static inline uint64_t zeo_atomic_u64_load(const zeo_atomic_u64 *cell, int order) {
    return (uint64_t)zeo_atomic_i64_load((const zeo_atomic_i64 *)cell, order);
}

static inline void zeo_atomic_u64_store(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    zeo_atomic_i64_store((const zeo_atomic_i64 *)cell, (int64_t)value, order);
}

static inline uint64_t zeo_atomic_u64_wrapping_fetch_add(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    return (uint64_t)zeo_atomic_i64_wrapping_fetch_add((const zeo_atomic_i64 *)cell, (int64_t)value, order);
}

static inline bool zeo_atomic_u64_compare_exchange(
    const zeo_atomic_u64 *cell,
    uint64_t expected,
    uint64_t desired,
    uint64_t *out,
    bool weak,
    int succ,
    int fail
) {
    int64_t prev = 0;
    bool ok = zeo_atomic_i64_compare_exchange((const zeo_atomic_i64 *)cell, (int64_t)expected, (int64_t)desired, &prev, weak, succ, fail);
    *out = (uint64_t)prev;
    return ok;
}

static inline uintptr_t zeo_atomic_usize_load(const zeo_atomic_usize *cell, int order) {
#if defined(_WIN64)
    return (uintptr_t)zeo_atomic_u64_load((const zeo_atomic_u64 *)cell, order);
#else
    return (uintptr_t)(uint32_t)zeo_atomic_i32_load((const zeo_atomic_i32 *)cell, order);
#endif
}

static inline void zeo_atomic_usize_store(const zeo_atomic_usize *cell, uintptr_t value, int order) {
#if defined(_WIN64)
    zeo_atomic_u64_store((const zeo_atomic_u64 *)cell, (uint64_t)value, order);
#else
    zeo_atomic_i32_store((const zeo_atomic_i32 *)cell, (int32_t)(uint32_t)value, order);
#endif
}

static inline uintptr_t zeo_atomic_usize_wrapping_fetch_add(const zeo_atomic_usize *cell, uintptr_t value, int order) {
#if defined(_WIN64)
    return (uintptr_t)zeo_atomic_u64_wrapping_fetch_add((const zeo_atomic_u64 *)cell, (uint64_t)value, order);
#else
    return (uintptr_t)(uint32_t)zeo_atomic_i32_wrapping_fetch_add((const zeo_atomic_i32 *)cell, (int32_t)(uint32_t)value, order);
#endif
}

static inline bool zeo_atomic_usize_compare_exchange(
    const zeo_atomic_usize *cell,
    uintptr_t expected,
    uintptr_t desired,
    uintptr_t *out,
    bool weak,
    int succ,
    int fail
) {
#if defined(_WIN64)
    uint64_t prev = 0;
    bool ok = zeo_atomic_u64_compare_exchange((const zeo_atomic_u64 *)cell, (uint64_t)expected, (uint64_t)desired, &prev, weak, succ, fail);
    *out = (uintptr_t)prev;
    return ok;
#else
    int32_t prev = 0;
    bool ok = zeo_atomic_i32_compare_exchange((const zeo_atomic_i32 *)cell, (int32_t)(uint32_t)expected, (int32_t)(uint32_t)desired, &prev, weak, succ, fail);
    *out = (uintptr_t)(uint32_t)prev;
    return ok;
#endif
}

#elif defined(__GNUC__) || defined(__clang__)
#include <string.h>
typedef struct { uint32_t value; } zeo_atomic_i32;
typedef struct { uintptr_t value; } zeo_atomic_usize;
typedef struct { int64_t value; } zeo_atomic_i64;
typedef struct { uint64_t value; } zeo_atomic_u64;
__extension__ _Static_assert(__atomic_always_lock_free(4, 0), "target lacks lock-free 32-bit atomics; no lock fallback is available");

static inline int zeo_atomic_memorder(int order) {
    switch (order) {
        case 0: return __ATOMIC_RELAXED;
        case 1: return __ATOMIC_ACQUIRE;
        case 2: return __ATOMIC_RELEASE;
        case 3: return __ATOMIC_ACQ_REL;
        default: return __ATOMIC_SEQ_CST;
    }
}

static inline int zeo_atomic_fail_memorder(int succ, int fail) {
    int f = fail;
    if (f == 2 || f == 3) f = 0;
    if (f == 4 && succ != 4) f = 1;
    if (f == 1 && (succ == 0 || succ == 2)) f = 0;
    return zeo_atomic_memorder(f);
}

static inline int32_t zeo_atomic_signed32(uint32_t bits) {
    int32_t value; memcpy(&value, &bits, sizeof(value)); return value;
}

static inline int32_t zeo_atomic_i32_load(const zeo_atomic_i32 *cell, int order) {
    return zeo_atomic_signed32(__atomic_load_n(&cell->value, zeo_atomic_memorder(order)));
}

static inline void zeo_atomic_i32_store(const zeo_atomic_i32 *cell, int32_t value, int order) {
    __atomic_store_n((uint32_t *)&cell->value, (uint32_t)value, zeo_atomic_memorder(order));
}

static inline int32_t zeo_atomic_i32_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value, int order) {
    return zeo_atomic_signed32(__atomic_fetch_add((uint32_t *)&cell->value, (uint32_t)value, zeo_atomic_memorder(order)));
}

static inline bool zeo_atomic_i32_compare_exchange(
    const zeo_atomic_i32 *cell,
    int32_t expected,
    int32_t desired,
    int32_t *out,
    bool weak,
    int succ,
    int fail
) {
    uint32_t exp_bits = (uint32_t)expected;
    bool ok = __atomic_compare_exchange_n(
        (uint32_t *)&cell->value,
        &exp_bits,
        (uint32_t)desired,
        weak,
        zeo_atomic_memorder(succ),
        zeo_atomic_fail_memorder(succ, fail)
    );
    *out = zeo_atomic_signed32(exp_bits);
    return ok;
}

static inline uintptr_t zeo_atomic_usize_load(const zeo_atomic_usize *cell, int order) {
    return __atomic_load_n(&cell->value, zeo_atomic_memorder(order));
}

static inline void zeo_atomic_usize_store(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    __atomic_store_n((uintptr_t *)&cell->value, value, zeo_atomic_memorder(order));
}

static inline uintptr_t zeo_atomic_usize_wrapping_fetch_add(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    return __atomic_fetch_add((uintptr_t *)&cell->value, value, zeo_atomic_memorder(order));
}

static inline bool zeo_atomic_usize_compare_exchange(
    const zeo_atomic_usize *cell,
    uintptr_t expected,
    uintptr_t desired,
    uintptr_t *out,
    bool weak,
    int succ,
    int fail
) {
    uintptr_t exp_bits = expected;
    bool ok = __atomic_compare_exchange_n(
        (uintptr_t *)&cell->value,
        &exp_bits,
        desired,
        weak,
        zeo_atomic_memorder(succ),
        zeo_atomic_fail_memorder(succ, fail)
    );
    *out = exp_bits;
    return ok;
}

static inline int64_t zeo_atomic_signed64(uint64_t bits) {
    int64_t value; memcpy(&value, &bits, sizeof(value)); return value;
}

static inline int64_t zeo_atomic_i64_load(const zeo_atomic_i64 *cell, int order) {
    return zeo_atomic_signed64(__atomic_load_n((const uint64_t *)&cell->value, zeo_atomic_memorder(order)));
}

static inline void zeo_atomic_i64_store(const zeo_atomic_i64 *cell, int64_t value, int order) {
    __atomic_store_n((uint64_t *)&cell->value, (uint64_t)value, zeo_atomic_memorder(order));
}

static inline int64_t zeo_atomic_i64_wrapping_fetch_add(const zeo_atomic_i64 *cell, int64_t value, int order) {
    return zeo_atomic_signed64(__atomic_fetch_add((uint64_t *)&cell->value, (uint64_t)value, zeo_atomic_memorder(order)));
}

static inline bool zeo_atomic_i64_compare_exchange(
    const zeo_atomic_i64 *cell,
    int64_t expected,
    int64_t desired,
    int64_t *out,
    bool weak,
    int succ,
    int fail
) {
    uint64_t exp_bits = (uint64_t)expected;
    bool ok = __atomic_compare_exchange_n(
        (uint64_t *)&cell->value,
        &exp_bits,
        (uint64_t)desired,
        weak,
        zeo_atomic_memorder(succ),
        zeo_atomic_fail_memorder(succ, fail)
    );
    *out = zeo_atomic_signed64(exp_bits);
    return ok;
}

static inline uint64_t zeo_atomic_u64_load(const zeo_atomic_u64 *cell, int order) {
    return __atomic_load_n(&cell->value, zeo_atomic_memorder(order));
}

static inline void zeo_atomic_u64_store(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    __atomic_store_n((uint64_t *)&cell->value, value, zeo_atomic_memorder(order));
}

static inline uint64_t zeo_atomic_u64_wrapping_fetch_add(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    return __atomic_fetch_add((uint64_t *)&cell->value, value, zeo_atomic_memorder(order));
}

static inline bool zeo_atomic_u64_compare_exchange(
    const zeo_atomic_u64 *cell,
    uint64_t expected,
    uint64_t desired,
    uint64_t *out,
    bool weak,
    int succ,
    int fail
) {
    uint64_t exp_bits = expected;
    bool ok = __atomic_compare_exchange_n(
        (uint64_t *)&cell->value,
        &exp_bits,
        desired,
        weak,
        zeo_atomic_memorder(succ),
        zeo_atomic_fail_memorder(succ, fail)
    );
    *out = exp_bits;
    return ok;
}
#else
#error "unsupported lock-free atomic backend"
#endif

static inline int32_t zeo_atomic_load(const zeo_atomic_i32 *cell) {
    return zeo_atomic_i32_load(cell, 4);
}

static inline void zeo_atomic_store(const zeo_atomic_i32 *cell, int32_t value) {
    zeo_atomic_i32_store(cell, value, 4);
}
