static inline uintptr_t zeo_map_hash_u64(uint64_t x) {
    x += 0x9e3779b97f4a7c15ULL;
    x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ULL;
    x = (x ^ (x >> 27)) * 0x94d049bb133111ebULL;
    x ^= x >> 31;
    return (uintptr_t)x;
}

static inline uintptr_t zeo_map_hash_bytes(const uint8_t *data, uintptr_t len) {
    uint64_t h = len;
    while (len >= sizeof(uint64_t)) {
        uint64_t word;
        memcpy(&word, data, sizeof(word));
        h = (h ^ word) * 0x9e3779b185ebca87ULL;
        h ^= h >> 29;
        data += sizeof(word);
        len -= sizeof(word);
    }
    for (uintptr_t i = 0; i < len; ++i) {
        h ^= (uint64_t)data[i];
        h *= 1099511628211ULL;
    }
    return zeo_map_hash_u64(h);
}

static inline bool zeo_map_bytes_eq(const uint8_t *a, uintptr_t alen, const uint8_t *b, uintptr_t blen) {
    return alen == blen && (!alen || memcmp(a, b, alen) == 0);
}

static inline uint8_t *zeo_map_copy_bytes(const uint8_t *data, uintptr_t len) {
    uint8_t *copy = (uint8_t *)malloc(len == 0 ? 1 : len);
    if (copy == NULL) return NULL;
    if (len) memcpy(copy, data, len);
    return copy;
}
