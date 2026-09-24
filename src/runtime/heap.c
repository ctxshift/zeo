static inline bool zeo_heap_allocate(uintptr_t length, uint8_t fill, zeo_buffer *output) {
    uint8_t *data = malloc(length == 0 ? 1 : length);
    if (data == NULL) return false;
    output->allocator = NULL;
    output->data = data;
    output->length = length;
    for (uintptr_t i = 0; i < length; ++i) data[i] = fill;
    return true;
}
