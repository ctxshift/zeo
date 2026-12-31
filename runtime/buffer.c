static inline bool zeo_resize(zeo_buffer *buffer, uintptr_t length, uint8_t fill) {
    if (buffer->allocator == NULL) {
        uint8_t *next = realloc(buffer->data, length == 0 ? 1 : length);
        if (next == NULL) return false;
        buffer->data = next;
    } else if (!zeo_capacity_fits(buffer->allocator->capacity, 0, length)) return false;
    zeo_fill_range((zeo_slice_mut){buffer->data, length}, buffer->length, fill);
    buffer->length = length;
    return true;
}
