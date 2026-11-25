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
