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

typedef struct { uint8_t const *data; uintptr_t length; } zeo_slice;
typedef struct { uint8_t *data; uintptr_t length; } zeo_slice_mut;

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
    if (length > arena->capacity - arena->offset) return false;
    output->data = arena->data + arena->offset;
    output->length = length;
    for (uintptr_t i = 0; i < length; ++i) output->data[i] = fill;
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
    if (allocator->used || length > allocator->capacity) return false;
    allocator->used = true;
    output->allocator = allocator;
    output->data = allocator->data;
    output->length = length;
    if (initialize) {
        for (uintptr_t i = 0; i < length; ++i) output->data[i] = fill;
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

static inline bool zeo_slices_equal(zeo_slice a, zeo_slice b) {
    if (a.length != b.length) return false;
    for (uintptr_t i = 0; i < a.length; ++i) {
        if (a.data[i] != b.data[i]) return false;
    }
    return true;
}

static inline uint32_t zeo_slices_cmp(zeo_slice a, zeo_slice b) {
    uintptr_t min_len = a.length < b.length ? a.length : b.length;
    for (uintptr_t i = 0; i < min_len; ++i) {
        if (a.data[i] < b.data[i]) return 0;
        if (a.data[i] > b.data[i]) return 2;
    }
    if (a.length < b.length) return 0;
    if (a.length > b.length) return 2;
    return 1;
}

static inline bool zeo_parse_u64(zeo_slice s, uint64_t *out) {
    if (s.length == 0) return false;
    uint64_t acc = 0;
    for (uintptr_t i = 0; i < s.length; ++i) {
        uint8_t c = s.data[i];
        if (c < '0' || c > '9') return false;
        uint64_t digit = (uint64_t)(c - '0');
        if (acc > (UINT64_MAX - digit) / 10ULL) return false;
        acc = acc * 10ULL + digit;
    }
    *out = acc;
    return true;
}

static inline bool zeo_parse_i64(zeo_slice s, int64_t *out) {
    if (s.length == 0) return false;
    uintptr_t i = 0;
    bool neg = false;
    if (s.data[0] == '-') {
        neg = true;
        i = 1;
    }
    if (i == s.length) return false;
    uint64_t limit = neg ? ((uint64_t)INT64_MAX + 1ULL) : (uint64_t)INT64_MAX;
    uint64_t acc = 0;
    for (; i < s.length; ++i) {
        uint8_t c = s.data[i];
        if (c < '0' || c > '9') return false;
        uint64_t digit = (uint64_t)(c - '0');
        if (acc > (limit - digit) / 10ULL) return false;
        acc = acc * 10ULL + digit;
    }
    if (neg) {
        if (acc == (uint64_t)INT64_MAX + 1ULL) {
            *out = INT64_MIN;
        } else {
            *out = -(int64_t)acc;
        }
    } else {
        *out = (int64_t)acc;
    }
    return true;
}
