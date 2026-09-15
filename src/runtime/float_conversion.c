/* Exact binary value: (-1)^negative * magnitude * 2^exponent. */
typedef struct { chalk_wide magnitude; int exponent; bool negative; unsigned special; } chalk_conversion_value;

static chalk_conversion_value chalk_conversion_integer(chalk_wide value, unsigned width, bool is_signed) {
    chalk_wide mask = chalk_conversion_mask(width);
    bool negative;
    value = chalk_wide_and(value, mask);
    negative = is_signed && chalk_wide_bit(value, width - 1);
    { chalk_conversion_value result = {negative ? chalk_wide_and(chalk_wide_negate(value), mask) : value, 0, negative, 0}; return result; }
}

static chalk_conversion_value chalk_conversion_float(uint64_t bits, unsigned width) {
    unsigned fraction = width == 32 ? 23 : 52;
    unsigned bias = width == 32 ? 127 : 1023;
    uint64_t exponent_mask = width == 32 ? 255 : 2047;
    uint64_t exponent = (bits >> fraction) & exponent_mask;
    uint64_t significand = bits & chalk_mask(fraction);
    chalk_conversion_value result = {{0, 0}, 0, (bits >> (width - 1)) != 0, 0};
    if (exponent == exponent_mask) { result.special = significand == 0 ? 1 : 2; return result; }
    if (exponent != 0) significand |= UINT64_C(1) << fraction;
    result.magnitude.lo = significand;
    result.exponent = (int)(exponent == 0 ? 1 : exponent) - (int)bias - (int)fraction;
    return result;
}

static unsigned chalk_conversion_width(chalk_wide value) {
    unsigned width = value.hi == 0 ? 0 : 64;
    uint64_t word = value.hi == 0 ? value.lo : value.hi;
    while (word != 0) { word >>= 1; width++; }
    return width;
}

static chalk_wide chalk_conversion_round(chalk_wide magnitude, unsigned shift, bool negative,
                                         unsigned mode, bool *inexact) {
    chalk_wide quotient, remainder;
    bool increment = false;
    if (shift == 0) { *inexact = false; return magnitude; }
    quotient = shift >= 128 ? chalk_wide_make(0, 0) : chalk_wide_right(magnitude, shift);
    remainder = shift >= 128 ? magnitude : chalk_wide_and(magnitude, chalk_conversion_mask(shift));
    *inexact = !chalk_wide_zero(remainder);
    if (*inexact) {
        if (mode == 2) increment = !negative;
        else if (mode == 3) increment = negative;
        else if (mode == 0 && shift <= 128) {
            chalk_wide half = chalk_wide_left(chalk_wide_make(1, 0), shift - 1);
            int comparison = chalk_wide_unsigned_compare(remainder, half);
            increment = comparison > 0 || (comparison == 0 && (quotient.lo & 1) != 0);
        }
    }
    return increment ? chalk_wide_add(quotient, chalk_wide_make(1, 0)) : quotient;
}

static chalk_wide_number chalk_convert_number(chalk_conversion_value value, unsigned width,
        bool is_signed, bool floating, bool exact, unsigned rounding) {
    chalk_wide_number result = {{0, 0}, 0};
    unsigned significant = chalk_conversion_width(value.magnitude);
    bool inexact = false;
    if (!floating) {
        chalk_wide magnitude = value.magnitude;
        chalk_wide limit = chalk_conversion_mask(width);
        if (value.special != 0) { result.error = 1; return result; }
        if (significant == 0) return result;
        if (value.exponent > 0) {
            if ((int)significant + value.exponent > 128) { result.error = 1; return result; }
            magnitude = chalk_wide_left(magnitude, (unsigned)value.exponent);
        } else magnitude = chalk_conversion_round(magnitude, (unsigned)-value.exponent, value.negative, rounding, &inexact);
        if (is_signed) {
            limit = chalk_wide_left(chalk_wide_make(1, 0), width - 1);
            if (!value.negative) limit = chalk_wide_sub(limit, chalk_wide_make(1, 0));
        }
        result.error = (exact && inexact) || (value.negative && !is_signed && !chalk_wide_zero(magnitude)) || chalk_wide_unsigned_compare(magnitude, limit) > 0;
        result.bits = chalk_wide_and(value.negative ? chalk_wide_negate(magnitude) : magnitude, chalk_conversion_mask(width));
        return result;
    } else {
        unsigned fraction = width == 32 ? 23 : 52;
        int bias = width == 32 ? 127 : 1023;
        int minimum = 1 - bias;
        uint64_t exponent_mask = width == 32 ? 255 : 2047;
        uint64_t sign = value.negative ? UINT64_C(1) << (width - 1) : 0;
        uint64_t infinity = exponent_mask << fraction;
        int highest, scale, shift;
        chalk_wide rounded;
        result.bits.lo = sign;
        if (value.special != 0) {
            result.error = exact && value.special == 2;
            result.bits.lo |= infinity | (value.special == 2 ? UINT64_C(1) << (fraction - 1) : 0);
            return result;
        }
        if (significant == 0) return result;
        highest = (int)significant - 1 + value.exponent;
        scale = (highest < minimum ? minimum : highest) - (int)fraction;
        shift = scale - value.exponent;
        rounded = shift > 0 ? chalk_conversion_round(value.magnitude, (unsigned)shift, value.negative, rounding, &inexact) : chalk_wide_left(value.magnitude, (unsigned)-shift);
        if (chalk_conversion_width(rounded) > fraction + 1) { rounded = chalk_wide_right(rounded, 1); scale++; }
        highest = scale + (int)fraction;
        if (highest > bias) {
            bool to_infinity = rounding == 0 || (rounding == 2 && !value.negative) || (rounding == 3 && value.negative);
            result.error = exact;
            result.bits.lo |= to_infinity ? infinity : infinity - 1;
            return result;
        }
        result.error = exact && inexact;
        if (rounded.lo >= (UINT64_C(1) << fraction)) result.bits.lo |= (uint64_t)(highest + bias) << fraction;
        result.bits.lo |= rounded.lo & chalk_mask(fraction);
        return result;
    }
}
