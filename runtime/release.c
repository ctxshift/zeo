#if !(defined(__wasm__) && !defined(__wasi__))
#include <stdlib.h>
#endif

#if defined(__wasm__) && !defined(__wasi__) && !defined(ZEO_HAS_HEAP_RUNTIME)
/* A separate unit can release text allocated by a unit that provides the heap. */
extern void zeo_text_heap_free(void *data) __attribute__((weak));
#define ZEO_RELEASE_HEAP zeo_text_heap_free
#else
#define ZEO_RELEASE_HEAP free
#endif

static inline void zeo_release(zeo_buffer buffer) {
    if (buffer.allocator == NULL) ZEO_RELEASE_HEAP(buffer.data);
    else buffer.allocator->used = false;
}

static inline void zeo_release_small(uint8_t *heap) {
    if (heap != NULL) ZEO_RELEASE_HEAP(heap);
}

#undef ZEO_RELEASE_HEAP
