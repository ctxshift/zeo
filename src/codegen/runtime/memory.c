/* Caller-owned byte storage with an explicit hosted heap capability. */
#if !(defined(__wasm__) && !defined(__wasi__))
#include <stdlib.h>
#endif
typedef struct { uint8_t reserved; } zeo_heap_allocator;
typedef struct {
    uint8_t *data;
    uintptr_t capacity;
    bool used;
} zeo_fixed_allocator;

typedef struct {
    zeo_fixed_allocator *allocator;
    uint8_t *data;
    uintptr_t length;
} zeo_buffer;

typedef struct { uint8_t reserved; } zeo_lease;
typedef struct { uint8_t const *data; uintptr_t length; } zeo_slice;
typedef struct { uint8_t *data; uintptr_t length; } zeo_slice_mut;

static inline uint8_t *zeo_empty_byte_ptr(void) {
    static uint8_t sentinel[1];
    return sentinel;
}

static inline void zeo_raw_copy(uint8_t *dst, uint8_t const *src, uintptr_t len) {
    if (len == 0) return;
#if defined(__wasm__) && !defined(__wasi__)
    if ((uintptr_t)dst > (uintptr_t)src && (uintptr_t)dst - (uintptr_t)src < len) {
        while (len != 0) {
            --len;
            dst[len] = src[len];
        }
    } else {
        for (uintptr_t i = 0; i < len; ++i) dst[i] = src[i];
    }
#else
    memmove(dst, src, len);
#endif
}

static inline bool zeo_capacity_fits(uintptr_t capacity, uintptr_t offset, uintptr_t length);

static inline void zeo_fill_range(zeo_slice_mut output, uintptr_t start, uint8_t value) {
    if (start < output.length) memset(output.data + start, value, output.length - start);
}

typedef struct { uint8_t *data; uintptr_t capacity; uintptr_t offset; } zeo_arena;
typedef struct { zeo_arena *arena; } zeo_region;

/* Keep the allocation boundary on MSVC for the same output-copy issue below. */
#if defined(_MSC_VER) && !defined(__clang__)
__declspec(noinline) static bool zeo_region_allocate(zeo_region const *region,
#else
static inline bool zeo_region_allocate(zeo_region const *region,
#endif
    uintptr_t length, uint8_t fill, zeo_slice_mut *output) {
    zeo_arena *arena = region->arena;
    if (!zeo_capacity_fits(arena->capacity, arena->offset, length)) return false;
    output->data = arena->data + arena->offset;
    output->length = length;
    zeo_fill_range((zeo_slice_mut){output->data, length}, 0, fill);
    arena->offset += length;
    return true;
}

/* MSVC 19.44 /O2 miscompiles the byte stores when this helper is inlined
 * across a prior failing allocation and its output is subsequently copied.
 * The runtime-input C17 fixture covers this shape with checks on and off. */
#if defined(_MSC_VER) && !defined(__clang__)
__declspec(noinline) static bool zeo_allocate(zeo_fixed_allocator *allocator,
#else
static inline bool zeo_allocate(zeo_fixed_allocator *allocator,
#endif
    uintptr_t length, uint8_t fill, bool initialize, zeo_buffer *output) {
    if (allocator->used || !zeo_capacity_fits(allocator->capacity, 0, length)) return false;
    allocator->used = true;
    output->allocator = allocator;
    output->data = allocator->data;
    output->length = length;
    if (initialize) {
        zeo_fill_range((zeo_slice_mut){output->data, length}, 0, fill);
    }
    return true;
}

static inline void zeo_memory_panic(char const *message) {
#if defined(__wasm__) && !defined(__wasi__)
    (void)message;
    __builtin_trap();
#else
    fputs(message, stderr);
    fflush(stderr);
    _Exit(101);
#endif
}

static inline uint32_t zeo_raw_read_u32(uint8_t const *ptr, uintptr_t offset) {
    uint32_t value;
    memcpy(&value, ptr + offset, sizeof(value));
    return value;
}

static inline void zeo_raw_write_u32(uint8_t *ptr, uintptr_t offset, uint32_t value) {
    memcpy(ptr + offset, &value, sizeof(value));
}

static inline uint64_t zeo_raw_read_u64(uint8_t const *ptr, uintptr_t offset) {
    uint64_t value;
    memcpy(&value, ptr + offset, sizeof(value));
    return value;
}

static inline void zeo_raw_write_u64(uint8_t *ptr, uintptr_t offset, uint64_t value) {
    memcpy(ptr + offset, &value, sizeof(value));
}

static inline uintptr_t zeo_raw_read_usize(uint8_t const *ptr, uintptr_t offset) {
    uintptr_t value;
    memcpy(&value, ptr + offset, sizeof(value));
    return value;
}

static inline void zeo_raw_write_usize(uint8_t *ptr, uintptr_t offset, uintptr_t value) {
    memcpy(ptr + offset, &value, sizeof(value));
}

/* A variable-length builtin can lower to a libc import on bare WebAssembly. */
static inline int zeo_compare_bytes(const uint8_t *a, const uint8_t *b, uintptr_t len) {
#if defined(__wasm__) && !defined(__wasi__)
    for (uintptr_t i = 0; i < len; ++i) {
        if (a[i] != b[i]) return (int)a[i] - (int)b[i];
    }
    return 0;
#else
    return len ? memcmp(a, b, len) : 0;
#endif
}

static inline bool zeo_slices_equal(zeo_slice a, zeo_slice b) {
    return a.length == b.length && zeo_compare_bytes(a.data, b.data, a.length) == 0;
}

static inline uint32_t zeo_slices_cmp(zeo_slice a, zeo_slice b) {
    uintptr_t min_len = a.length < b.length ? a.length : b.length;
    int order = zeo_compare_bytes(a.data, b.data, min_len);
    if (order < 0) return 0;
    if (order > 0) return 2;
    if (a.length < b.length) return 0;
    if (a.length > b.length) return 2;
    return 1;
}

/* Copying each word permits unaligned addresses and avoids aliasing assumptions. */
static inline uintptr_t zeo_find_byte_offset(zeo_slice source, uint8_t byte) {
    const uintptr_t ones = UINTPTR_MAX / 255;
    uintptr_t i = 0;
    while (source.length - i >= sizeof(uintptr_t)) {
        uintptr_t word;
        memcpy(&word, source.data + i, sizeof(word));
        word ^= ones * byte;
        if ((word - ones) & ~word & (ones * 128)) break;
        i += sizeof(word);
    }
    while (i < source.length && source.data[i] != byte) ++i;
    return i;
}
