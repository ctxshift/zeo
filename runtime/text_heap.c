#if defined(__wasm__) && !defined(__wasi__)
__attribute__((weak)) void zeo_text_heap_free(void *data) {
    free(data);
}
#endif

/* Error tags match TextError: EmbeddedZero = 1, OutOfMemory = 2. */
static inline uint32_t zeo_text_copy_heap(zeo_slice source, bool terminated, zeo_buffer *output) {
    if (terminated) {
        if (zeo_find_byte_offset(source, 0) != source.length) return 1;
        if (source.length == UINTPTR_MAX) return 2;
    }
    uintptr_t length = source.length + (terminated ? 1 : 0);
    if (!zeo_heap_allocate(length, 0, output)) return 2;
    if (source.length) memcpy(output->data, source.data, source.length);
    return 0;
}

#if defined(_MSC_VER) && !defined(__clang__)
__declspec(noinline) static uint32_t zeo_text_copy_small(
#else
static inline uint32_t zeo_text_copy_small(
#endif
    zeo_slice source, uintptr_t inline_capacity, uint8_t **out_heap,
    uintptr_t *out_length, uint8_t *stack) {
    if (zeo_find_byte_offset(source, 0) != source.length) return 1;
    if (source.length == UINTPTR_MAX) return 2;
    uintptr_t length = source.length + 1;
    uint8_t *data = stack;
    uint8_t *heap = NULL;
    if (length > inline_capacity) {
        zeo_buffer buffer;
        if (!zeo_heap_allocate(length, 0, &buffer)) return 2;
        heap = buffer.data;
        data = heap;
    }
    if (source.length) memcpy(data, source.data, source.length);
    data[source.length] = 0;
    *out_heap = heap;
    *out_length = length;
    return 0;
}
