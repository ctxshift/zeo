static inline bool zeo_parse_u64(zeo_slice s, uint64_t *out) {
    return zeo_decimal_magnitude(s, 0, UINT64_MAX, out);
}

static inline bool zeo_parse_i64(zeo_slice s, int64_t *out) {
    bool neg = s.length != 0 && s.data[0] == '-';
    uint64_t limit = (uint64_t)INT64_MAX + (uint64_t)neg;
    uint64_t magnitude;
    if (!zeo_decimal_magnitude(s, neg ? 1 : 0, limit, &magnitude)) return false;
    *out = neg && magnitude == limit ? INT64_MIN :
        (neg ? -(int64_t)magnitude : (int64_t)magnitude);
    return true;
}
