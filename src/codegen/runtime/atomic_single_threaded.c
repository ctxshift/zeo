/* Single-threaded atomic elision: plain non-atomic loads, stores, fetch_add, and compare_exchange. */
typedef struct { int32_t value; } zeo_atomic_i32;
typedef struct { uintptr_t value; } zeo_atomic_usize;
typedef struct { int64_t value; } zeo_atomic_i64;
typedef struct { uint64_t value; } zeo_atomic_u64;

static inline int32_t zeo_atomic_i32_load(const zeo_atomic_i32 *cell, int order) {
    (void)order;
    return cell->value;
}

static inline void zeo_atomic_i32_store(const zeo_atomic_i32 *cell, int32_t value, int order) {
    (void)order;
    ((zeo_atomic_i32 *)cell)->value = value;
}

static inline int32_t zeo_atomic_i32_wrapping_fetch_add(const zeo_atomic_i32 *cell, int32_t value, int order) {
    (void)order;
    int32_t prev = cell->value;
    ((zeo_atomic_i32 *)cell)->value = (int32_t)((uint32_t)prev + (uint32_t)value);
    return prev;
}

static inline bool zeo_atomic_i32_compare_exchange(
    const zeo_atomic_i32 *cell,
    int32_t expected,
    int32_t desired,
    int32_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    int32_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_i32 *)cell)->value = desired;
        return true;
    }
    return false;
}

static inline uintptr_t zeo_atomic_usize_load(const zeo_atomic_usize *cell, int order) {
    (void)order;
    return cell->value;
}

static inline void zeo_atomic_usize_store(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    (void)order;
    ((zeo_atomic_usize *)cell)->value = value;
}

static inline uintptr_t zeo_atomic_usize_wrapping_fetch_add(const zeo_atomic_usize *cell, uintptr_t value, int order) {
    (void)order;
    uintptr_t prev = cell->value;
    ((zeo_atomic_usize *)cell)->value = prev + value;
    return prev;
}

static inline bool zeo_atomic_usize_compare_exchange(
    const zeo_atomic_usize *cell,
    uintptr_t expected,
    uintptr_t desired,
    uintptr_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    uintptr_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_usize *)cell)->value = desired;
        return true;
    }
    return false;
}

static inline int64_t zeo_atomic_i64_load(const zeo_atomic_i64 *cell, int order) {
    (void)order;
    return cell->value;
}

static inline void zeo_atomic_i64_store(const zeo_atomic_i64 *cell, int64_t value, int order) {
    (void)order;
    ((zeo_atomic_i64 *)cell)->value = value;
}

static inline int64_t zeo_atomic_i64_wrapping_fetch_add(const zeo_atomic_i64 *cell, int64_t value, int order) {
    (void)order;
    int64_t prev = cell->value;
    ((zeo_atomic_i64 *)cell)->value = (int64_t)((uint64_t)prev + (uint64_t)value);
    return prev;
}

static inline bool zeo_atomic_i64_compare_exchange(
    const zeo_atomic_i64 *cell,
    int64_t expected,
    int64_t desired,
    int64_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    int64_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_i64 *)cell)->value = desired;
        return true;
    }
    return false;
}

static inline uint64_t zeo_atomic_u64_load(const zeo_atomic_u64 *cell, int order) {
    (void)order;
    return cell->value;
}

static inline void zeo_atomic_u64_store(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    (void)order;
    ((zeo_atomic_u64 *)cell)->value = value;
}

static inline uint64_t zeo_atomic_u64_wrapping_fetch_add(const zeo_atomic_u64 *cell, uint64_t value, int order) {
    (void)order;
    uint64_t prev = cell->value;
    ((zeo_atomic_u64 *)cell)->value = prev + value;
    return prev;
}

static inline bool zeo_atomic_u64_compare_exchange(
    const zeo_atomic_u64 *cell,
    uint64_t expected,
    uint64_t desired,
    uint64_t *out,
    bool weak,
    int succ,
    int fail
) {
    (void)weak;
    (void)succ;
    (void)fail;
    uint64_t prev = cell->value;
    *out = prev;
    if (prev == expected) {
        ((zeo_atomic_u64 *)cell)->value = desired;
        return true;
    }
    return false;
}

static inline int32_t zeo_atomic_load(const zeo_atomic_i32 *cell) {
    return zeo_atomic_i32_load(cell, 4);
}

static inline void zeo_atomic_store(const zeo_atomic_i32 *cell, int32_t value) {
    zeo_atomic_i32_store(cell, value, 4);
}
