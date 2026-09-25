/* Error tags match TextError: EmbeddedZero = 1, OutOfMemory = 2. */
#if defined(_MSC_VER) && !defined(__clang__)
__declspec(noinline) static uint32_t zeo_text_copy(zeo_fixed_allocator *allocator,
#else
static inline uint32_t zeo_text_copy(zeo_fixed_allocator *allocator,
#endif
    zeo_slice source, bool terminated, zeo_buffer *output) {
    if (terminated) {
        for (uintptr_t i = 0; i < source.length; ++i) if (source.data[i] == 0) return 1;
        if (source.length == UINTPTR_MAX) return 2;
    }
    uintptr_t length = source.length + (terminated ? 1 : 0);
    if (!zeo_allocate(allocator, length, 0, false, output)) return 2;
    for (uintptr_t i = 0; i < source.length; ++i) output->data[i] = source.data[i];
    if (terminated) output->data[source.length] = 0;
    return 0;
}
