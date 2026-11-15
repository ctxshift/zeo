static inline bool zeo_resize(zeo_buffer *buffer, uintptr_t length, uint8_t fill) {
    if (buffer->allocator == NULL) {
        uint8_t *next = realloc(buffer->data, length == 0 ? 1 : length);
        if (next == NULL) return false;
        buffer->data = next;
    } else if (length > buffer->allocator->capacity) return false;
    for (uintptr_t i = buffer->length; i < length; ++i) buffer->data[i] = fill;
    buffer->length = length;
    return true;
}

static inline void zeo_release(zeo_buffer buffer) {
    if (buffer.allocator == NULL) free(buffer.data);
    else buffer.allocator->used = false;
}
