/* All concurrent accesses use these sequentially consistent operations.
   Construction/movement occur only with exclusive ownership of the storage. */
#if defined(_MSC_VER) && (defined(_M_IX86) || defined(_M_X64) || defined(_M_ARM64))
#include <intrin.h>
typedef struct { long value; } zeo_atomic_i32;
_Static_assert(sizeof(long) == 4, "32-bit interlocked storage required");
static inline int32_t zeo_atomic_load(const zeo_atomic_i32 *cell) {
    return (int32_t)_InterlockedCompareExchange((volatile long *)&cell->value, 0, 0);
}
static inline void zeo_atomic_store(const zeo_atomic_i32 *cell, int32_t value) {
    (void)_InterlockedExchange((volatile long *)&cell->value, (long)value);
}
static inline int32_t zeo_atomic_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value) {
    return (int32_t)_InterlockedExchangeAdd((volatile long *)&cell->value, (long)value);
}
#elif defined(__GNUC__) || defined(__clang__)
#include <string.h>
typedef struct { uint32_t value; } zeo_atomic_i32;
__extension__ _Static_assert(__atomic_always_lock_free(4, 0), "target lacks lock-free 32-bit atomics; no lock fallback is available");
static inline int32_t zeo_atomic_signed(uint32_t bits) {
    int32_t value; memcpy(&value, &bits, sizeof(value)); return value;
}
static inline int32_t zeo_atomic_load(const zeo_atomic_i32 *cell) {
    return zeo_atomic_signed(__atomic_load_n(&cell->value, __ATOMIC_SEQ_CST));
}
static inline void zeo_atomic_store(const zeo_atomic_i32 *cell, int32_t value) {
    __atomic_store_n((uint32_t *)&cell->value, (uint32_t)value, __ATOMIC_SEQ_CST);
}
static inline int32_t zeo_atomic_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value) {
    return zeo_atomic_signed(__atomic_fetch_add((uint32_t *)&cell->value, (uint32_t)value, __ATOMIC_SEQ_CST));
}
#else
#error "unsupported lock-free atomic backend"
#endif
