/* A heap-owned hash table. Keys are copied and each value has aligned storage
 * suitable for its generated C type. The compiler enforces value size and
 * prevents mutation while a lookup reference remains live. */
typedef struct {
    uint8_t *key;
    uintptr_t key_size, hash;
    void *value;
    uint8_t state;
} zdev_map_slot;

typedef struct {
    zdev_map_slot *slots;
    uintptr_t capacity, length, tombstones;
} zdev_map;

static inline bool zdev_map_init(zdev_map *map, uintptr_t capacity) {
    if (capacity > SIZE_MAX / sizeof(zdev_map_slot)) return false;
    zdev_map_slot *slots = capacity ? calloc(capacity, sizeof(*slots)) : NULL;
    if (capacity && !slots) return false;
    *map = (zdev_map){slots, capacity, 0, 0};
    return true;
}

static inline zdev_map_slot *zdev_map_entry(const zdev_map *map, zeo_slice key, uintptr_t hash) {
    if (!map->capacity) return NULL;
    uintptr_t index = hash % map->capacity;
    for (uintptr_t step = 0; step < map->capacity; ++step) {
        zdev_map_slot *slot = &map->slots[index];
        if (slot->state == 0) break;
        if (slot->state == 1 && slot->hash == hash &&
            zeo_map_bytes_eq(slot->key, slot->key_size, key.data, key.length)) return slot;
        if (++index == map->capacity) index = 0;
    }
    return NULL;
}

static inline zdev_map_slot *zdev_map_available(zdev_map *map, uintptr_t hash) {
    uintptr_t index = hash % map->capacity;
    while (map->slots[index].state == 1) {
        if (++index == map->capacity) index = 0;
    }
    return &map->slots[index];
}

static inline bool zdev_map_reserve(zdev_map *map) {
    const uintptr_t capacity = map->capacity;
    const uintptr_t threshold = capacity - capacity / 4 - (capacity % 4 != 0);
    if (map->length + map->tombstones < threshold) return true;
    uintptr_t expanded;
    if (!capacity) expanded = 8;
    else if (capacity >= 8 && map->length <= capacity / 4) expanded = capacity;
    else if (capacity <= SIZE_MAX / 2) expanded = capacity * 2;
    else return false;

    zdev_map replacement;
    if (!zdev_map_init(&replacement, expanded)) return false;
    for (uintptr_t index = 0; index < capacity; ++index) {
        const zdev_map_slot old = map->slots[index];
        if (old.state == 1) *zdev_map_available(&replacement, old.hash) = old;
    }
    replacement.length = map->length;
    free(map->slots);
    *map = replacement;
    return true;
}

/* -1 is allocation failure, 0 a new entry, 1 an overwritten entry. */
static inline int zdev_map_insert(zdev_map *map, zeo_slice key, const void *value,
                                  size_t value_size, void *previous) {
    const uintptr_t hash = zeo_map_hash_bytes(key.data, key.length);
    zdev_map_slot *slot = zdev_map_entry(map, key, hash);
    if (slot) {
        memcpy(previous, slot->value, value_size);
        memcpy(slot->value, value, value_size);
        return 1;
    }
    uint8_t *copy = zeo_map_copy_bytes(key.data, key.length);
    if (!copy) return -1;
    void *storage = malloc(value_size);
    if (!storage || !zdev_map_reserve(map)) {
        free(copy);
        free(storage);
        return -1;
    }
    memcpy(storage, value, value_size);
    slot = zdev_map_available(map, hash);
    if (slot->state == 2) --map->tombstones;
    *slot = (zdev_map_slot){copy, key.length, hash, storage, 1};
    ++map->length;
    return 0;
}

static inline void *zdev_map_get(const zdev_map *map, zeo_slice key) {
    const zdev_map_slot *slot = zdev_map_entry(map, key, zeo_map_hash_bytes(key.data, key.length));
    return slot ? slot->value : NULL;
}

static inline bool zdev_map_remove(zdev_map *map, zeo_slice key, void *value, size_t value_size) {
    zdev_map_slot *slot = zdev_map_entry(map, key, zeo_map_hash_bytes(key.data, key.length));
    if (!slot) return false;
    memcpy(value, slot->value, value_size);
    free(slot->key);
    free(slot->value);
    *slot = (zdev_map_slot){.state = 2};
    --map->length;
    ++map->tombstones;
    return true;
}

static inline void zdev_map_end(zdev_map map) {
    for (uintptr_t index = 0; index < map.capacity; ++index) {
        if (map.slots[index].state == 1) {
            free(map.slots[index].key);
            free(map.slots[index].value);
        }
    }
    free(map.slots);
}
