/* Conversions use a uniform unsigned magnitude, never an invalid C cast. */
static chalk_wide chalk_conversion_mask(unsigned width) {
    return width <= 64 ? chalk_wide_make(chalk_mask(width), 0) : chalk_wide_mask(width);
}

static chalk_wide_number chalk_convert_integer(chalk_wide value, unsigned source_width,
        bool source_signed, unsigned target_width, bool target_signed, bool truncate) {
    chalk_wide source_mask = chalk_conversion_mask(source_width);
    chalk_wide target_mask = chalk_conversion_mask(target_width);
    bool negative;
    chalk_wide magnitude, limit, result;
    int error;
    value = chalk_wide_and(value, source_mask);
    negative = source_signed && chalk_wide_bit(value, source_width - 1);
    magnitude = negative ? chalk_wide_and(chalk_wide_negate(value), source_mask) : value;
    limit = target_mask;
    if (target_signed) {
        limit = chalk_wide_left(chalk_wide_make(1, 0), target_width - 1);
        if (!negative) limit = chalk_wide_sub(limit, chalk_wide_make(1, 0));
    }
    error = !truncate && ((negative && !target_signed && !chalk_wide_zero(magnitude)) ||
                         chalk_wide_unsigned_compare(magnitude, limit) > 0);
    result = negative ? chalk_wide_negate(magnitude) : magnitude;
    { chalk_wide_number converted = {chalk_wide_and(result, target_mask), error}; return converted; }
}

static void chalk_require_conversion(int error) {
    if (error) {
        fputs("Chalk panic: numeric conversion failed\n", stderr);
        fflush(stderr);
        _Exit(101);
    }
}
