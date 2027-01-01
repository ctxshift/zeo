/* All concurrent accesses use these explicit-ordering atomic operations.
   Construction/movement occur only with exclusive ownership of the storage. */
#ifndef ZEO_MAYBE_UNUSED
#if defined(__GNUC__) || defined(__clang__)
#define ZEO_MAYBE_UNUSED __attribute__((unused))
#else
#define ZEO_MAYBE_UNUSED
#endif
#endif

#if defined(__GNUC__) || defined(__clang__)
#include <string.h>
typedef struct { uint8_t value; } zeo_atomic_bool;
typedef struct { uint32_t value; } zeo_atomic_i32;
typedef struct { uint32_t value; } zeo_atomic_u32;
typedef struct { uintptr_t value; } zeo_atomic_usize;
typedef struct { int64_t value; } zeo_atomic_i64;
typedef struct { uint64_t value; } zeo_atomic_u64;
__extension__ _Static_assert(__atomic_always_lock_free(1, 0), "target lacks lock-free 8-bit atomics; no lock fallback is available");
__extension__ _Static_assert(__atomic_always_lock_free(4, 0), "target lacks lock-free 32-bit atomics; no lock fallback is available");

ZEO_MAYBE_UNUSED static inline int zeo_atomic_memorder(int order) {
    switch (order) {
        case 0: return __ATOMIC_RELAXED;
        case 1: return __ATOMIC_ACQUIRE;
        case 2: return __ATOMIC_RELEASE;
        case 3: return __ATOMIC_ACQ_REL;
        default: return __ATOMIC_SEQ_CST;
    }
}

ZEO_MAYBE_UNUSED static inline int zeo_atomic_fail_memorder(int succ, int fail) {
    int f = fail;
    if (f == 2 || f == 3) f = 0;
    if (f == 4 && succ != 4) f = 1;
    if (f == 1 && (succ == 0 || succ == 2)) f = 0;
    return zeo_atomic_memorder(f);
}

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_bool_load(const zeo_atomic_bool *cell, int order) {
    return __atomic_load_n(&cell->value, zeo_atomic_memorder(order)) != 0;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_bool_store(const zeo_atomic_bool *cell, bool value, int order) {
    uint8_t byte = value ? 1u : 0u;
    __atomic_store_n((uint8_t *)&cell->value, byte, zeo_atomic_memorder(order));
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
    uint8_t exp_byte = expected ? 1u : 0u;
    uint8_t des_byte = desired ? 1u : 0u;
    bool ok = __atomic_compare_exchange_n(
        (uint8_t *)&cell->value,
        &exp_byte,
        des_byte,
        weak,
        zeo_atomic_memorder(succ),
        zeo_atomic_fail_memorder(succ, fail)
    );
    *out = exp_byte != 0;
    return ok;
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_signed32(uint32_t bits) {
    int32_t value; memcpy(&value, &bits, sizeof(value)); return value;
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_i32_load(const zeo_atomic_i32 *cell, int order) {
    return zeo_atomic_signed32(__atomic_load_n(&cell->value, zeo_atomic_memorder(order)));
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_i32_store(const zeo_atomic_i32 *cell, int32_t value, int order) {
    __atomic_store_n((uint32_t *)&cell->value, (uint32_t)value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_i32_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value, int order) {
    return zeo_atomic_signed32(__atomic_fetch_add((uint32_t *)&cell->value, (uint32_t)value, zeo_atomic_memorder(order)));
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

ZEO_MAYBE_UNUSED static inline uint32_t zeo_atomic_u32_load(const zeo_atomic_u32 *cell, int order) {
    return __atomic_load_n(&cell->value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_u32_store(const zeo_atomic_u32 *cell, uint32_t value, int order) {
    __atomic_store_n((uint32_t *)&cell->value, value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_atomic_u32_wrapping_fetch_add(const zeo_atomic_u32 *cell, uint32_t value, int order) {
    return __atomic_fetch_add((uint32_t *)&cell->value, value, zeo_atomic_memorder(order));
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
    uint32_t exp_bits = expected;
    bool ok = __atomic_compare_exchange_n(
        (uint32_t *)&cell->value,
        &exp_bits,
        desired,
        weak,
        zeo_atomic_memorder(succ),
        zeo_atomic_fail_memorder(succ, fail)
    );
    *out = exp_bits;
    return ok;
}

ZEO_MAYBE_UNUSED static inline uintptr_t zeo_atomic_usize_load(const zeo_atomic_usize *cell, int order) {
    return __atomic_load_n(&cell->value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_usize_store(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    __atomic_store_n((uintptr_t *)&cell->value, value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline uintptr_t zeo_atomic_usize_wrapping_fetch_add(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    return __atomic_fetch_add((uintptr_t *)&cell->value, value, zeo_atomic_memorder(order));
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

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_signed64(uint64_t bits) {
    int64_t value; memcpy(&value, &bits, sizeof(value)); return value;
}

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_i64_load(const zeo_atomic_i64 *cell, int order) {
    return zeo_atomic_signed64(__atomic_load_n((const uint64_t *)&cell->value, zeo_atomic_memorder(order)));
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_i64_store(const zeo_atomic_i64 *cell, int64_t value, int order) {
    __atomic_store_n((uint64_t *)&cell->value, (uint64_t)value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_i64_wrapping_fetch_add(const zeo_atomic_i64 *cell, int64_t value, int order) {
    return zeo_atomic_signed64(__atomic_fetch_add((uint64_t *)&cell->value, (uint64_t)value, zeo_atomic_memorder(order)));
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

ZEO_MAYBE_UNUSED static inline uint64_t zeo_atomic_u64_load(const zeo_atomic_u64 *cell, int order) {
    return __atomic_load_n(&cell->value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_u64_store(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    __atomic_store_n((uint64_t *)&cell->value, value, zeo_atomic_memorder(order));
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_atomic_u64_wrapping_fetch_add(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    return __atomic_fetch_add((uint64_t *)&cell->value, value, zeo_atomic_memorder(order));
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

#elif defined(_MSC_VER) && (defined(_M_IX86) || defined(_M_X64) || defined(_M_ARM64))
#include <intrin.h>
typedef struct { unsigned char value; } zeo_atomic_bool;
typedef struct { long value; } zeo_atomic_i32;
typedef struct { unsigned long value; } zeo_atomic_u32;
typedef struct { int64_t value; } zeo_atomic_i64;
typedef struct { uint64_t value; } zeo_atomic_u64;
#if defined(_WIN64)
typedef struct { uint64_t value; } zeo_atomic_usize;
#else
typedef struct { unsigned long value; } zeo_atomic_usize;
#endif
_Static_assert(sizeof(long) == 4, "32-bit interlocked storage required");
_Static_assert(sizeof(unsigned long) == 4, "32-bit unsigned interlocked storage required");
_Static_assert(sizeof(__int64) == 8, "64-bit interlocked storage required");

ZEO_MAYBE_UNUSED static inline bool zeo_atomic_bool_load(const zeo_atomic_bool *cell, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        return *(const volatile unsigned char *)&cell->value != 0;
    }
    if (order == 1) {
        unsigned char value = *(const volatile unsigned char *)&cell->value;
        _ReadWriteBarrier();
        return value != 0;
    }
#endif
    (void)order;
    return _InterlockedCompareExchange8((volatile char *)&cell->value, 0, 0) != 0;
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_bool_store(const zeo_atomic_bool *cell, bool value, int order) {
    unsigned char byte = value ? 1u : 0u;
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        *(volatile unsigned char *)&cell->value = byte;
        return;
    }
    if (order == 2) {
        _ReadWriteBarrier();
        *(volatile unsigned char *)&cell->value = byte;
        return;
    }
#endif
    (void)order;
    (void)_InterlockedExchange8((volatile char *)&cell->value, (char)byte);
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
    char exp_byte = expected ? 1 : 0;
    char des_byte = desired ? 1 : 0;
    char prev = _InterlockedCompareExchange8((volatile char *)&cell->value, des_byte, exp_byte);
    *out = prev != 0;
    return prev == exp_byte;
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_i32_load(const zeo_atomic_i32 *cell, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        return (int32_t)*(const volatile long *)&cell->value;
    }
    if (order == 1) {
        long value = *(const volatile long *)&cell->value;
        _ReadWriteBarrier();
        return (int32_t)value;
    }
#endif
    (void)order;
    return (int32_t)_InterlockedCompareExchange((volatile long *)&cell->value, 0, 0);
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_i32_store(const zeo_atomic_i32 *cell, int32_t value, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        *(volatile long *)&cell->value = (long)value;
        return;
    }
    if (order == 2) {
        _ReadWriteBarrier();
        *(volatile long *)&cell->value = (long)value;
        return;
    }
#endif
    (void)order;
    (void)_InterlockedExchange((volatile long *)&cell->value, (long)value);
}

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_i32_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value, int order) {
    (void)order;
    return (int32_t)_InterlockedExchangeAdd((volatile long *)&cell->value, (long)value);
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
    int32_t prev = (int32_t)_InterlockedCompareExchange((volatile long *)&cell->value, (long)desired, (long)expected);
    *out = prev;
    return prev == expected;
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_msvc_u32_load(const unsigned long *slot, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        return (uint32_t)*(const volatile unsigned long *)slot;
    }
    if (order == 1) {
        unsigned long value = *(const volatile unsigned long *)slot;
        _ReadWriteBarrier();
        return (uint32_t)value;
    }
#endif
    (void)order;
    return (uint32_t)(unsigned long)_InterlockedCompareExchange((volatile long *)slot, 0, 0);
}

ZEO_MAYBE_UNUSED static inline void zeo_msvc_u32_store(const unsigned long *slot, uint32_t value, int order) {
#if defined(_M_X64) || defined(_M_IX86)
    if (order == 0) {
        *(volatile unsigned long *)slot = (unsigned long)value;
        return;
    }
    if (order == 2) {
        _ReadWriteBarrier();
        *(volatile unsigned long *)slot = (unsigned long)value;
        return;
    }
#endif
    (void)order;
    (void)_InterlockedExchange((volatile long *)slot, (long)(unsigned long)value);
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_msvc_u32_wrapping_fetch_add(const unsigned long *slot, uint32_t value, int order) {
    (void)order;
    return (uint32_t)(unsigned long)_InterlockedExchangeAdd((volatile long *)slot, (long)(unsigned long)value);
}

ZEO_MAYBE_UNUSED static inline bool zeo_msvc_u32_compare_exchange(
    const unsigned long *slot,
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
    uint32_t prev = (uint32_t)(unsigned long)_InterlockedCompareExchange(
        (volatile long *)slot,
        (long)(unsigned long)desired,
        (long)(unsigned long)expected
    );
    *out = prev;
    return prev == expected;
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_atomic_u32_load(const zeo_atomic_u32 *cell, int order) {
    return zeo_msvc_u32_load(&cell->value, order);
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_u32_store(const zeo_atomic_u32 *cell, uint32_t value, int order) {
    zeo_msvc_u32_store(&cell->value, value, order);
}

ZEO_MAYBE_UNUSED static inline uint32_t zeo_atomic_u32_wrapping_fetch_add(const zeo_atomic_u32 *cell, uint32_t value, int order) {
    return zeo_msvc_u32_wrapping_fetch_add(&cell->value, value, order);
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
    return zeo_msvc_u32_compare_exchange(&cell->value, expected, desired, out, weak, succ, fail);
}

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_i64_load(const zeo_atomic_i64 *cell, int order) {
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

ZEO_MAYBE_UNUSED static inline void zeo_atomic_i64_store(const zeo_atomic_i64 *cell, int64_t value, int order) {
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

ZEO_MAYBE_UNUSED static inline int64_t zeo_atomic_i64_wrapping_fetch_add(const zeo_atomic_i64 *cell, int64_t value, int order) {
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
    int64_t prev = (int64_t)_InterlockedCompareExchange64((volatile __int64 *)&cell->value, (__int64)desired, (__int64)expected);
    *out = prev;
    return prev == expected;
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_msvc_u64_load(const uint64_t *slot, int order) {
#if defined(_M_X64)
    if (order == 0) {
        return *(const volatile uint64_t *)slot;
    }
    if (order == 1) {
        uint64_t value = *(const volatile uint64_t *)slot;
        _ReadWriteBarrier();
        return value;
    }
#endif
    (void)order;
    return (uint64_t)_InterlockedCompareExchange64((volatile __int64 *)slot, 0, 0);
}

ZEO_MAYBE_UNUSED static inline void zeo_msvc_u64_store(const uint64_t *slot, uint64_t value, int order) {
#if defined(_M_X64)
    if (order == 0) {
        *(volatile uint64_t *)slot = value;
        return;
    }
    if (order == 2) {
        _ReadWriteBarrier();
        *(volatile uint64_t *)slot = value;
        return;
    }
#endif
    (void)order;
#if defined(_M_X64) || defined(_M_ARM64)
    (void)_InterlockedExchange64((volatile __int64 *)slot, (__int64)value);
#else
    __int64 cur = _InterlockedCompareExchange64((volatile __int64 *)slot, 0, 0);
    for (;;) {
        __int64 prev = _InterlockedCompareExchange64((volatile __int64 *)slot, (__int64)value, cur);
        if (prev == cur) break;
        cur = prev;
    }
#endif
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_msvc_u64_wrapping_fetch_add(const uint64_t *slot, uint64_t value, int order) {
    (void)order;
#if defined(_M_X64) || defined(_M_ARM64)
    return (uint64_t)_InterlockedExchangeAdd64((volatile __int64 *)slot, (__int64)value);
#else
    __int64 cur = _InterlockedCompareExchange64((volatile __int64 *)slot, 0, 0);
    for (;;) {
        __int64 next = (__int64)((uint64_t)cur + value);
        __int64 prev = _InterlockedCompareExchange64((volatile __int64 *)slot, next, cur);
        if (prev == cur) return (uint64_t)prev;
        cur = prev;
    }
#endif
}

ZEO_MAYBE_UNUSED static inline bool zeo_msvc_u64_compare_exchange(
    const uint64_t *slot,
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
    uint64_t prev = (uint64_t)_InterlockedCompareExchange64((volatile __int64 *)slot, (__int64)desired, (__int64)expected);
    *out = prev;
    return prev == expected;
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_atomic_u64_load(const zeo_atomic_u64 *cell, int order) {
    return zeo_msvc_u64_load(&cell->value, order);
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_u64_store(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    zeo_msvc_u64_store(&cell->value, value, order);
}

ZEO_MAYBE_UNUSED static inline uint64_t zeo_atomic_u64_wrapping_fetch_add(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    return zeo_msvc_u64_wrapping_fetch_add(&cell->value, value, order);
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
    return zeo_msvc_u64_compare_exchange(&cell->value, expected, desired, out, weak, succ, fail);
}

ZEO_MAYBE_UNUSED static inline uintptr_t zeo_atomic_usize_load(const zeo_atomic_usize *cell, int order) {
#if defined(_WIN64)
    return (uintptr_t)zeo_msvc_u64_load(&cell->value, order);
#else
    return (uintptr_t)zeo_msvc_u32_load(&cell->value, order);
#endif
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_usize_store(const zeo_atomic_usize *cell, uintptr_t value, int order) {
#if defined(_WIN64)
    zeo_msvc_u64_store(&cell->value, (uint64_t)value, order);
#else
    zeo_msvc_u32_store(&cell->value, (uint32_t)value, order);
#endif
}

ZEO_MAYBE_UNUSED static inline uintptr_t zeo_atomic_usize_wrapping_fetch_add(const zeo_atomic_usize *cell, uintptr_t value, int order) {
#if defined(_WIN64)
    return (uintptr_t)zeo_msvc_u64_wrapping_fetch_add(&cell->value, (uint64_t)value, order);
#else
    return (uintptr_t)zeo_msvc_u32_wrapping_fetch_add(&cell->value, (uint32_t)value, order);
#endif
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
#if defined(_WIN64)
    uint64_t prev = 0;
    bool ok = zeo_msvc_u64_compare_exchange(&cell->value, (uint64_t)expected, (uint64_t)desired, &prev, weak, succ, fail);
    *out = (uintptr_t)prev;
    return ok;
#else
    uint32_t prev = 0;
    bool ok = zeo_msvc_u32_compare_exchange(&cell->value, (uint32_t)expected, (uint32_t)desired, &prev, weak, succ, fail);
    *out = (uintptr_t)prev;
    return ok;
#endif
}
#else
#error "unsupported lock-free atomic backend"
#endif

ZEO_MAYBE_UNUSED static inline int32_t zeo_atomic_load(const zeo_atomic_i32 *cell) {
    return zeo_atomic_i32_load(cell, 4);
}

ZEO_MAYBE_UNUSED static inline void zeo_atomic_store(const zeo_atomic_i32 *cell, int32_t value) {
    zeo_atomic_i32_store(cell, value, 4);
}

ZEO_MAYBE_UNUSED static inline void zeo_spin_pause(void) {
#if defined(__GNUC__) || defined(__clang__)
#if defined(__i386__) || defined(__x86_64__)
    __builtin_ia32_pause();
#elif defined(__aarch64__)
    /* Keep the compiler barrier on both sides of the hint. GCC 13 lacks
       the intrinsic, and basic asm is implicitly volatile. */
    __atomic_signal_fence(__ATOMIC_SEQ_CST);
#if defined(__clang__)
    __builtin_arm_yield();
#else
    __asm__("yield");
#endif
    __atomic_signal_fence(__ATOMIC_SEQ_CST);
#elif defined(__arm__)
    __asm__ __volatile__("yield" ::: "memory");
#endif
#elif defined(_MSC_VER)
#if defined(_M_IX86) || defined(_M_X64)
    _mm_pause();
#elif defined(_M_ARM64)
    __yield();
#endif
#endif
}

ZEO_MAYBE_UNUSED static inline void zeo_spinlock_lock(const zeo_atomic_u32 *state, const char *file, int line) {
    (void)file;
    (void)line;
    for (;;) {
        uint32_t prev = 0;
        if (zeo_atomic_u32_compare_exchange(state, 0u, 1u, &prev, true, 1, 0)) {
            return;
        }
        while (zeo_atomic_u32_load(state, 0) != 0u) {
            zeo_spin_pause();
        }
    }
}

ZEO_MAYBE_UNUSED static inline bool zeo_spinlock_try_lock(const zeo_atomic_u32 *state) {
    uint32_t prev = 0;
    return zeo_atomic_u32_compare_exchange(state, 0u, 1u, &prev, false, 1, 0);
}

ZEO_MAYBE_UNUSED static inline void zeo_spinlock_unlock(const zeo_atomic_u32 *state) {
    zeo_atomic_u32_store(state, 0u, 2);
}
