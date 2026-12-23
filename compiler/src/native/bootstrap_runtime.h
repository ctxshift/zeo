#ifndef ZDEV_BOOTSTRAP_RUNTIME_H
#define ZDEV_BOOTSTRAP_RUNTIME_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <limits.h>
#if !(defined(__wasm__) && !defined(__wasi__))
#include <string.h>
#endif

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
#if defined(_M_X64) || defined(__SSE2__)
#include <emmintrin.h>
#endif
#include "memory.c"
#include "search.c"
#include "heap.c"
#include "text.c"
#include "text_heap.c"
#include "map.c"
#include "buffer.c"
#include "release.c"
#include "ascii.c"
#include "utf8.c"
#ifdef ZDEV_HOST_FS
#include "host_os.c"
#endif
#ifdef ZDEV_HOST_DL
#include "dl.c"
#endif
#ifdef ZDEV_HOST_EXEC
#include "exec.c"
#endif

typedef struct { uint32_t tag; union { unsigned char empty; } payload; } zdev_error;
typedef struct { uint8_t *data; uintptr_t capacity, length; bool heap; } zdev_vector;

/* A heap-owned hash table. Keys are copied and each value has aligned storage
 * suitable for its generated C type. The compiler enforces value size and
 * prevents mutation while a lookup reference remains live. */
typedef struct {
    uint8_t *key;
    uintptr_t key_size, hash;
    void *value;
    uint8_t state;
} zdev_map_slot;

typedef struct {
    zdev_map_slot *slots;
    uintptr_t capacity, length, tombstones;
} zdev_map;

static inline bool zdev_map_init(zdev_map *map, uintptr_t capacity) {
    if (capacity > SIZE_MAX / sizeof(zdev_map_slot)) return false;
    zdev_map_slot *slots = capacity ? calloc(capacity, sizeof(*slots)) : NULL;
    if (capacity && !slots) return false;
    *map = (zdev_map){slots, capacity, 0, 0};
    return true;
}

static inline zdev_map_slot *zdev_map_entry(const zdev_map *map, zeo_slice key, uintptr_t hash) {
    if (!map->capacity) return NULL;
    uintptr_t index = hash % map->capacity;
    for (uintptr_t step = 0; step < map->capacity; ++step) {
        zdev_map_slot *slot = &map->slots[index];
        if (slot->state == 0) break;
        if (slot->state == 1 && slot->hash == hash &&
            zeo_map_bytes_eq(slot->key, slot->key_size, key.data, key.length)) return slot;
        if (++index == map->capacity) index = 0;
    }
    return NULL;
}

static inline zdev_map_slot *zdev_map_available(zdev_map *map, uintptr_t hash) {
    uintptr_t index = hash % map->capacity;
    while (map->slots[index].state == 1) {
        if (++index == map->capacity) index = 0;
    }
    return &map->slots[index];
}

static inline bool zdev_map_reserve(zdev_map *map) {
    const uintptr_t capacity = map->capacity;
    const uintptr_t threshold = capacity - capacity / 4 - (capacity % 4 != 0);
    if (map->length + map->tombstones < threshold) return true;
    uintptr_t expanded;
    if (!capacity) expanded = 8;
    else if (capacity >= 8 && map->length <= capacity / 4) expanded = capacity;
    else if (capacity <= SIZE_MAX / 2) expanded = capacity * 2;
    else return false;

    zdev_map replacement;
    if (!zdev_map_init(&replacement, expanded)) return false;
    for (uintptr_t index = 0; index < capacity; ++index) {
        const zdev_map_slot old = map->slots[index];
        if (old.state == 1) *zdev_map_available(&replacement, old.hash) = old;
    }
    replacement.length = map->length;
    free(map->slots);
    *map = replacement;
    return true;
}

/* -1 is allocation failure, 0 a new entry, 1 an overwritten entry. */
static inline int zdev_map_insert(zdev_map *map, zeo_slice key, const void *value,
                                  size_t value_size, void *previous) {
    const uintptr_t hash = zeo_map_hash_bytes(key.data, key.length);
    zdev_map_slot *slot = zdev_map_entry(map, key, hash);
    if (slot) {
        memcpy(previous, slot->value, value_size);
        memcpy(slot->value, value, value_size);
        return 1;
    }
    uint8_t *copy = zeo_map_copy_bytes(key.data, key.length);
    if (!copy) return -1;
    void *storage = malloc(value_size);
    if (!storage || !zdev_map_reserve(map)) {
        free(copy);
        free(storage);
        return -1;
    }
    memcpy(storage, value, value_size);
    slot = zdev_map_available(map, hash);
    if (slot->state == 2) --map->tombstones;
    *slot = (zdev_map_slot){copy, key.length, hash, storage, 1};
    ++map->length;
    return 0;
}

static inline void *zdev_map_get(const zdev_map *map, zeo_slice key) {
    const zdev_map_slot *slot = zdev_map_entry(map, key, zeo_map_hash_bytes(key.data, key.length));
    return slot ? slot->value : NULL;
}

static inline bool zdev_map_remove(zdev_map *map, zeo_slice key, void *value, size_t value_size) {
    zdev_map_slot *slot = zdev_map_entry(map, key, zeo_map_hash_bytes(key.data, key.length));
    if (!slot) return false;
    memcpy(value, slot->value, value_size);
    free(slot->key);
    free(slot->value);
    *slot = (zdev_map_slot){.state = 2};
    --map->length;
    ++map->tombstones;
    return true;
}

static inline void zdev_map_end(zdev_map map) {
    for (uintptr_t index = 0; index < map.capacity; ++index) {
        if (map.slots[index].state == 1) {
            free(map.slots[index].key);
            free(map.slots[index].value);
        }
    }
    free(map.slots);
}

static inline bool zeo_capacity_fits(uintptr_t capacity, uintptr_t offset, uintptr_t length) {
    return offset <= capacity && length <= capacity - offset;
}

static inline void zdev_require(bool condition, const char *reason, const char *file, int line) {
    if (!condition) {
#if defined(__wasm__) && !defined(__wasi__)
        zeo_runtime_panic(reason, file, line);
#else
        char message[128];
        snprintf(message, sizeof message, "Zeo panic: %s\n", reason);
        zeo_runtime_panic(message, file, line);
#endif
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

static inline bool zdev_ascii(zeo_slice text) {
    for (uintptr_t i = 0; i < text.length; ++i) {
        if (text.data[i] >= 0x80) return false;
    }
    return true;
}

static inline bool zdev_decimal(zeo_slice text, uintptr_t start, uint64_t limit, uint64_t *out) {
    if (start >= text.length) return false;
    uint64_t value = 0;
    for (uintptr_t i = start; i < text.length; ++i) {
        unsigned digit = (unsigned)text.data[i] - '0';
        if (digit > 9 || value > (limit - digit) / 10) return false;
        value = value * 10 + digit;
    }
    *out = value;
    return true;
}

static inline bool zdev_parse_u64(zeo_slice text, uint64_t *out) {
    return zdev_decimal(text, 0, UINT64_MAX, out);
}

static inline bool zdev_parse_i64(zeo_slice text, int64_t *out) {
    bool negative = text.length && text.data[0] == '-';
    uint64_t magnitude;
    if (!zdev_decimal(text, negative, (uint64_t)INT64_MAX + negative, &magnitude)) return false;
    *out = magnitude > INT64_MAX ? INT64_MIN : negative ? -(int64_t)magnitude : (int64_t)magnitude;
    return true;
}

static inline bool zdev_find(zeo_slice text, zeo_slice needle, uintptr_t *offset) {
    if (needle.length > text.length) return false;
    if (needle.length == 0) {
        *offset = 0;
        return true;
    }
    for (uintptr_t i = 0; i <= text.length - needle.length; ++i) {
        if (zeo_compare_bytes(text.data + i, needle.data, needle.length) == 0) {
            *offset = i;
            return true;
        }
    }
    return false;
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
