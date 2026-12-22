#ifndef ZDEV_BOOTSTRAP_RUNTIME_H
#define ZDEV_BOOTSTRAP_RUNTIME_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <limits.h>
#include <string.h>

#if defined(ZDEV_FLOAT)
#if ZDEV_FLOAT_FAST
#define ZEO_FLOAT_FAST 1
#else
#include "float_env.c"
#endif
#include "float.c"
#endif

/* Explicit numeric operations still test for overflow in unchecked builds. */
#define ZEO_CHECKED 1
#define ZEO_CHECK(condition) (condition)
#define ZEO_CALCULATE zeo_calculate
#define ZEO_WIDE_CALCULATE zeo_wide_calculate
#include "integer.c"
#include "wide_integer.c"
#include "conversion.c"
#undef ZEO_WIDE_CALCULATE
#undef ZEO_CALCULATE
#undef ZEO_CHECK
#undef ZEO_CHECKED

/* Only implicit operations use the unchecked arithmetic implementations. */
#if ZDEV_CHECKS
#define zdev_calculate zeo_calculate
#define zdev_wide_calculate zeo_wide_calculate
#else
#define ZEO_CHECKED 0
#define ZEO_CHECK(condition) 0
#define ZEO_CALCULATE zdev_calculate
#define ZEO_WIDE_CALCULATE zdev_wide_calculate
#include "integer.c"
#include "wide_integer.c"
#undef ZEO_WIDE_CALCULATE
#undef ZEO_CALCULATE
#undef ZEO_CHECK
#undef ZEO_CHECKED
#endif

#include "byte_vectors.h"
#include "memory.c"
#include "heap.c"
#include "buffer.c"
#include "release.c"
#include "ascii.c"
#include "utf8.c"

typedef struct { uint32_t tag; union { unsigned char empty; } payload; } zdev_error;
typedef struct { uint8_t *data; uintptr_t capacity, length; bool heap; } zdev_vector;

static inline bool zeo_capacity_fits(uintptr_t capacity, uintptr_t offset, uintptr_t length) {
    return offset <= capacity && length <= capacity - offset;
}

static inline void zdev_require(bool condition, const char *reason, const char *file, int line) {
    if (!condition) {
        char message[128];
        snprintf(message, sizeof message, "Zeo panic: %s\n", reason);
        zeo_runtime_panic(message, file, line);
    }
}

#if ZDEV_CHECKS
static inline void zdev_number_check(int error, const char *file, int line) {
    zeo_require_number((zeo_number){0, error}, file, line);
}

static inline void zdev_bound(uint64_t index, uintptr_t length, const char *reason,
                              const char *file, int line) {
    zdev_require(index < length, reason, file, line);
}

static inline void zdev_bound_wide(zeo_wide index, uintptr_t length, const char *reason,
                                   const char *file, int line) {
    zdev_require(index.hi == 0 && index.lo < length, reason, file, line);
}
#else
#define zdev_number_check(error, file, line) ((void)0)
#define zdev_bound(index, length, reason, file, line) ((void)0)
#define zdev_bound_wide(index, length, reason, file, line) ((void)0)
#endif

static inline void zdev_unreachable(void) {
    zeo_runtime_panic("Zeo panic: unreachable match\n", NULL, 0);
}

static inline bool zdev_prefix(zeo_slice value, zeo_slice prefix) {
    return prefix.length <= value.length && zeo_compare_bytes(value.data, prefix.data, prefix.length) == 0;
}

static inline bool zdev_suffix(zeo_slice value, zeo_slice suffix) {
    return suffix.length == 0 || (suffix.length <= value.length &&
        zeo_compare_bytes(value.data + (value.length - suffix.length), suffix.data, suffix.length) == 0);
}

static inline bool zdev_vector_init(zdev_vector *out, uintptr_t capacity, size_t item_size) {
    if (capacity > SIZE_MAX / item_size) return false;
    uint8_t *data = calloc(capacity ? capacity : 1, item_size);
    if (!data) return false;
    *out = (zdev_vector){data, capacity, 0, true};
    return true;
}

static inline bool zdev_vector_grow(zdev_vector *vector, uintptr_t capacity, size_t item_size) {
    if (capacity <= vector->capacity) return true;
    if (!vector->heap || capacity > SIZE_MAX / item_size) return false;
    uint8_t *next = realloc(vector->data, capacity * item_size);
    if (!next) return false;
    vector->data = next;
    vector->capacity = capacity;
    return true;
}

static inline bool zdev_vector_push(zdev_vector *vector, const void *item, size_t item_size) {
    if (vector->length == vector->capacity) return false;
    memcpy(vector->data + vector->length * item_size, item, item_size);
    ++vector->length;
    return true;
}

static inline bool zdev_vector_pop(zdev_vector *vector, void *item, size_t item_size) {
    if (vector->length == 0) return false;
    --vector->length;
    memcpy(item, vector->data + vector->length * item_size, item_size);
    return true;
}

#endif
