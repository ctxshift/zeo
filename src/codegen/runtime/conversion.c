/* Conversions use a uniform unsigned magnitude, never an invalid C cast. */
static zeo_wide zeo_conversion_mask(unsigned width) {
    return width <= 64 ? zeo_wide_make(zeo_mask(width), 0) : zeo_wide_mask(width);
}

static zeo_wide_number zeo_convert_integer(zeo_wide value, unsigned source_width,
        bool source_signed, unsigned target_width, bool target_signed, bool truncate) {
    if (source_width <= 64 && target_width <= 64) {
        uint64_t source_mask = zeo_mask(source_width);
        uint64_t target_mask = zeo_mask(target_width);
        uint64_t bits = value.lo & source_mask;
        bool negative = source_signed && (bits & (UINT64_C(1) << (source_width - 1))) != 0;
        uint64_t magnitude = negative ? (UINT64_C(0) - bits) & source_mask : bits;
        uint64_t limit = target_signed ? (UINT64_C(1) << (target_width - 1)) - !negative : target_mask;
        int error = !truncate && ((negative && !target_signed && magnitude != 0) || magnitude > limit);
        zeo_wide_number converted = {zeo_wide_make((negative ? UINT64_C(0) - magnitude : magnitude) & target_mask, 0), error};
        return converted;
    }
    zeo_wide source_mask = zeo_conversion_mask(source_width);
    zeo_wide target_mask = zeo_conversion_mask(target_width);
    bool negative;
    zeo_wide magnitude, limit, result;
    int error;
    value = zeo_wide_and(value, source_mask);
    negative = source_signed && zeo_wide_bit(value, source_width - 1);
    magnitude = negative ? zeo_wide_and(zeo_wide_negate(value), source_mask) : value;
    limit = target_mask;
    if (target_signed) {
        limit = zeo_wide_left(zeo_wide_make(1, 0), target_width - 1);
        if (!negative) limit = zeo_wide_sub(limit, zeo_wide_make(1, 0));
    }
    error = !truncate && ((negative && !target_signed && !zeo_wide_zero(magnitude)) ||
                         zeo_wide_unsigned_compare(magnitude, limit) > 0);
    result = negative ? zeo_wide_negate(magnitude) : magnitude;
    { zeo_wide_number converted = {zeo_wide_and(result, target_mask), error}; return converted; }
}

static void zeo_require_conversion(int error) {
    if (error) {
#if defined(__wasm__) && !defined(__wasi__)
        __builtin_trap();
#else
        fputs("Zeo panic: numeric conversion failed\n", stderr);
        fflush(stderr);
        _Exit(101);
#endif
    }
}
