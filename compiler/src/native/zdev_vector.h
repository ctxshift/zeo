#ifndef ZDEV_VECTOR_H
#define ZDEV_VECTOR_H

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
