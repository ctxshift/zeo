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
