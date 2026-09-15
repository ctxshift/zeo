/* Caller-owned byte storage; no heap, global allocator, or implicit cleanup. */
typedef struct {
    uint8_t *data;
    uintptr_t capacity;
    bool used;
} chalk_fixed_allocator;

typedef struct {
    chalk_fixed_allocator *allocator;
    uint8_t *data;
    uintptr_t length;
} chalk_buffer;

typedef struct { uint8_t const *data; uintptr_t length; } chalk_slice;
typedef struct { uint8_t *data; uintptr_t length; } chalk_slice_mut;

typedef struct { uint8_t *data; uintptr_t capacity; uintptr_t offset; } chalk_arena;
typedef struct { chalk_arena *arena; } chalk_region;

/* Keep the allocation boundary on MSVC for the same output-copy issue below. */
#if defined(_MSC_VER) && !defined(__clang__)
__declspec(noinline) static bool chalk_region_allocate(chalk_region const *region,
#else
static inline bool chalk_region_allocate(chalk_region const *region,
#endif
    uintptr_t length, uint8_t fill, chalk_slice_mut *output) {
    chalk_arena *arena = region->arena;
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
__declspec(noinline) static bool chalk_allocate(chalk_fixed_allocator *allocator,
#else
static inline bool chalk_allocate(chalk_fixed_allocator *allocator,
#endif
    uintptr_t length, uint8_t fill, bool initialize, chalk_buffer *output) {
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

static inline void chalk_memory_panic(char const *message) {
    fputs(message, stderr);
    fflush(stderr);
    _Exit(101);
}
