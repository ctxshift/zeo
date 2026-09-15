/* Conversions use a uniform unsigned magnitude, never an invalid C cast. */
static zeo_wide zeo_conversion_mask(unsigned width) {
    return width <= 64 ? zeo_wide_make(zeo_mask(width), 0) : zeo_wide_mask(width);
}

static zeo_wide_number zeo_convert_integer(zeo_wide value, unsigned source_width,
        bool source_signed, unsigned target_width, bool target_signed, bool truncate) {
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
        fputs("Zeo panic: numeric conversion failed\n", stderr);
        fflush(stderr);
        _Exit(101);
    }
}
