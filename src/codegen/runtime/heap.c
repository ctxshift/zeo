#if defined(__wasm__) && !defined(__wasi__)
#define ZEO_HEAP_PAGE_SIZE ((uintptr_t)65536)
#define ZEO_HEAP_ALIGN ((uintptr_t)16)

typedef struct zeo_heap_block {
    uintptr_t size;
    uintptr_t free;
    struct zeo_heap_block *next;
    struct zeo_heap_block *prev;
} zeo_heap_block;

typedef struct {
    zeo_heap_block *head;
    zeo_heap_block *tail;
} zeo_heap_state;

__attribute__((weak)) zeo_heap_state zeo_heap = {0};

static inline void zeo_heap_split(zeo_heap_block *block, uintptr_t aligned) {
    if (block->size < aligned + sizeof(zeo_heap_block) + ZEO_HEAP_ALIGN) return;
    zeo_heap_block *rem = (zeo_heap_block *)((uint8_t *)block + sizeof(zeo_heap_block) + aligned);
    rem->size = block->size - aligned - sizeof(zeo_heap_block);
    rem->free = 1;
    rem->next = block->next;
    rem->prev = block;
    if (rem->next != NULL) rem->next->prev = rem;
    block->next = rem;
    block->size = aligned;
    if (zeo_heap.tail == block) zeo_heap.tail = rem;
    if (rem->next != NULL && rem->next->free &&
        (uint8_t *)rem + sizeof(zeo_heap_block) + rem->size == (uint8_t *)rem->next) {
        zeo_heap_block *next = rem->next;
        rem->size += sizeof(zeo_heap_block) + next->size;
        rem->next = next->next;
        if (next->next != NULL) next->next->prev = rem;
        if (zeo_heap.tail == next) zeo_heap.tail = rem;
    }
}

static inline zeo_heap_block *zeo_heap_grow(uintptr_t aligned) {
    uintptr_t needed = sizeof(zeo_heap_block) + aligned;
    if (needed > UINTPTR_MAX - (ZEO_HEAP_PAGE_SIZE - 1)) return NULL;
    uintptr_t pages = (needed + (ZEO_HEAP_PAGE_SIZE - 1)) / ZEO_HEAP_PAGE_SIZE;
    if (pages == 0) pages = 1;
    if (pages > UINTPTR_MAX / ZEO_HEAP_PAGE_SIZE) return NULL;
    uintptr_t region_size = pages * ZEO_HEAP_PAGE_SIZE;
    uintptr_t prev_pages = (uintptr_t)__builtin_wasm_memory_grow(0, (size_t)pages);
    if (prev_pages == (uintptr_t)-1) return NULL;
    if (prev_pages > (UINTPTR_MAX - region_size) / ZEO_HEAP_PAGE_SIZE) return NULL;
    uint8_t *region = (uint8_t *)(prev_pages * ZEO_HEAP_PAGE_SIZE);
    if (region == NULL) {
        if (region_size <= ZEO_HEAP_ALIGN + sizeof(zeo_heap_block)) return NULL;
        region += ZEO_HEAP_ALIGN;
        region_size -= ZEO_HEAP_ALIGN;
    }
    if (zeo_heap.tail != NULL && zeo_heap.tail->free &&
        (uint8_t *)zeo_heap.tail + sizeof(zeo_heap_block) + zeo_heap.tail->size == region) {
        zeo_heap.tail->size += region_size;
        return zeo_heap.tail;
    }
    zeo_heap_block *block = (zeo_heap_block *)region;
    block->size = region_size - sizeof(zeo_heap_block);
    block->free = 1;
    block->next = NULL;
    block->prev = zeo_heap.tail;
    if (zeo_heap.tail != NULL) zeo_heap.tail->next = block;
    else zeo_heap.head = block;
    zeo_heap.tail = block;
    return block;
}

static inline void *zeo_heap_alloc(size_t size) {
    uintptr_t req = size == 0 ? 1 : (uintptr_t)size;
    if (req > UINTPTR_MAX - (ZEO_HEAP_ALIGN - 1) - sizeof(zeo_heap_block)) return NULL;
    uintptr_t aligned = (req + (ZEO_HEAP_ALIGN - 1)) & ~(ZEO_HEAP_ALIGN - 1);
    zeo_heap_block *block = zeo_heap.head;
    while (block != NULL) {
        if (block->free && block->size >= aligned) break;
        block = block->next;
    }
    if (block == NULL) {
        block = zeo_heap_grow(aligned);
        if (block == NULL) return NULL;
    }
    zeo_heap_split(block, aligned);
    block->free = 0;
    return (void *)((uint8_t *)block + sizeof(zeo_heap_block));
}

static inline void *zeo_heap_calloc(size_t count, size_t size) {
    if (count != 0 && (uintptr_t)size > UINTPTR_MAX / (uintptr_t)count) return NULL;
    uintptr_t total = (uintptr_t)count * (uintptr_t)size;
    void *ptr = zeo_heap_alloc(total);
    if (ptr != NULL) memset(ptr, 0, total == 0 ? 1 : total);
    return ptr;
}

static inline void zeo_heap_free(void *ptr) {
    if (ptr == NULL) return;
    zeo_heap_block *block = (zeo_heap_block *)((uint8_t *)ptr - sizeof(zeo_heap_block));
    block->free = 1;
    while (block->next != NULL && block->next->free &&
           (uint8_t *)block + sizeof(zeo_heap_block) + block->size == (uint8_t *)block->next) {
        zeo_heap_block *next = block->next;
        block->size += sizeof(zeo_heap_block) + next->size;
        block->next = next->next;
        if (next->next != NULL) next->next->prev = block;
        if (zeo_heap.tail == next) zeo_heap.tail = block;
    }
    if (block->prev != NULL && block->prev->free &&
        (uint8_t *)block->prev + sizeof(zeo_heap_block) + block->prev->size == (uint8_t *)block) {
        zeo_heap_block *prev = block->prev;
        prev->size += sizeof(zeo_heap_block) + block->size;
        prev->next = block->next;
        if (block->next != NULL) block->next->prev = prev;
        if (zeo_heap.tail == block) zeo_heap.tail = prev;
    }
}

static inline void *zeo_heap_realloc(void *ptr, size_t size) {
    if (ptr == NULL) return zeo_heap_alloc(size);
    if (size == 0) {
        zeo_heap_free(ptr);
        return NULL;
    }
    uintptr_t req = (uintptr_t)size;
    if (req > UINTPTR_MAX - (ZEO_HEAP_ALIGN - 1) - sizeof(zeo_heap_block)) return NULL;
    uintptr_t aligned = (req + (ZEO_HEAP_ALIGN - 1)) & ~(ZEO_HEAP_ALIGN - 1);
    zeo_heap_block *block = (zeo_heap_block *)((uint8_t *)ptr - sizeof(zeo_heap_block));
    if (block->size >= aligned) {
        zeo_heap_split(block, aligned);
        return ptr;
    }
    if (block->next != NULL && block->next->free &&
        (uint8_t *)block + sizeof(zeo_heap_block) + block->size == (uint8_t *)block->next &&
        block->size + sizeof(zeo_heap_block) + block->next->size >= aligned) {
        zeo_heap_block *next = block->next;
        block->size += sizeof(zeo_heap_block) + next->size;
        block->next = next->next;
        if (next->next != NULL) next->next->prev = block;
        if (zeo_heap.tail == next) zeo_heap.tail = block;
        zeo_heap_split(block, aligned);
        return ptr;
    }
    void *next_ptr = zeo_heap_alloc(size);
    if (next_ptr == NULL) return NULL;
    uintptr_t copy_size = block->size < req ? block->size : req;
    memcpy(next_ptr, ptr, copy_size);
    zeo_heap_free(ptr);
    return next_ptr;
}

#define malloc zeo_heap_alloc
#define calloc zeo_heap_calloc
#define realloc zeo_heap_realloc
#define free zeo_heap_free
#define ZEO_HAS_HEAP_RUNTIME 1
#endif

static inline bool zeo_heap_allocate(uintptr_t length, uint8_t fill, zeo_buffer *output) {
    uint8_t *data = malloc(length == 0 ? 1 : length);
    if (data == NULL) return false;
    output->allocator = NULL;
    output->data = data;
    output->length = length;
    zeo_fill_range((zeo_slice_mut){data, length}, 0, fill);
    return true;
}
