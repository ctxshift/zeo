/* Error tags match TextError: EmbeddedZero = 1, OutOfMemory = 2. */
#if defined(_MSC_VER) && !defined(__clang__)
__declspec(noinline) static uint32_t zeo_text_copy(zeo_fixed_allocator *allocator,
#else
static inline uint32_t zeo_text_copy(zeo_fixed_allocator *allocator,
#endif
    zeo_slice source, bool terminated, zeo_buffer *output) {
    if (terminated) {
        if (zeo_find_byte_offset(source, 0) != source.length) return 1;
        if (source.length == UINTPTR_MAX) return 2;
    }
    uintptr_t length = source.length + (terminated ? 1 : 0);
    if (!zeo_allocate(allocator, length, 0, false, output)) return 2;
    if (source.length) memcpy(output->data, source.data, source.length);
    if (terminated) output->data[source.length] = 0;
    return 0;
}

static inline uint32_t zeo_text_c_string_into(uint8_t *dst, uintptr_t capacity,
    zeo_slice source, zeo_slice *output) {
    if (zeo_find_byte_offset(source, 0) != source.length) return 1;
    if (source.length == UINTPTR_MAX || source.length + 1 > capacity) return 2;
    if (source.length) memcpy(dst, source.data, source.length);
    dst[source.length] = 0;
    *output = (zeo_slice){dst, source.length + 1};
    return 0;
}
