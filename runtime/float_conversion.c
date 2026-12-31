/* Exact binary value: (-1)^negative * magnitude * 2^exponent. */
typedef struct { zeo_wide magnitude; int exponent; bool negative; unsigned special; } zeo_conversion_value;

static zeo_conversion_value zeo_conversion_integer(zeo_wide value, unsigned width, bool is_signed) {
    zeo_wide mask = zeo_conversion_mask(width);
    bool negative;
    value = zeo_wide_and(value, mask);
    negative = is_signed && zeo_wide_bit(value, width - 1);
    { zeo_conversion_value result = {negative ? zeo_wide_and(zeo_wide_negate(value), mask) : value, 0, negative, 0}; return result; }
}

static zeo_conversion_value zeo_conversion_float(uint64_t bits, unsigned width) {
    unsigned fraction = width == 32 ? 23 : 52;
    unsigned bias = width == 32 ? 127 : 1023;
    uint64_t exponent_mask = width == 32 ? 255 : 2047;
    uint64_t exponent = (bits >> fraction) & exponent_mask;
    uint64_t significand = bits & zeo_mask(fraction);
    zeo_conversion_value result = {{0, 0}, 0, (bits >> (width - 1)) != 0, 0};
    if (exponent == exponent_mask) { result.special = significand == 0 ? 1 : 2; return result; }
    if (exponent != 0) significand |= UINT64_C(1) << fraction;
    result.magnitude.lo = significand;
    result.exponent = (int)(exponent == 0 ? 1 : exponent) - (int)bias - (int)fraction;
    return result;
}

static unsigned zeo_conversion_width(zeo_wide value) {
    unsigned width = value.hi == 0 ? 0 : 64;
    uint64_t word = value.hi == 0 ? value.lo : value.hi;
    while (word != 0) { word >>= 1; width++; }
    return width;
}

static zeo_wide zeo_conversion_round(zeo_wide magnitude, unsigned shift, bool negative,
                                         unsigned mode, bool *inexact) {
    zeo_wide quotient, remainder;
    bool increment = false;
    if (shift == 0) { *inexact = false; return magnitude; }
    quotient = shift >= 128 ? zeo_wide_make(0, 0) : zeo_wide_right(magnitude, shift);
    remainder = shift >= 128 ? magnitude : zeo_wide_and(magnitude, zeo_conversion_mask(shift));
    *inexact = !zeo_wide_zero(remainder);
    if (*inexact) {
        if (mode == 2) increment = !negative;
        else if (mode == 3) increment = negative;
        else if (mode == 0 && shift <= 128) {
            zeo_wide half = zeo_wide_left(zeo_wide_make(1, 0), shift - 1);
            int comparison = zeo_wide_unsigned_compare(remainder, half);
            increment = comparison > 0 || (comparison == 0 && (quotient.lo & 1) != 0);
        }
    }
    return increment ? zeo_wide_add(quotient, zeo_wide_make(1, 0)) : quotient;
}

static zeo_wide_number zeo_convert_number(zeo_conversion_value value, unsigned width,
        bool is_signed, bool floating, bool exact, unsigned rounding) {
    zeo_wide_number result = {{0, 0}, 0};
    unsigned significant = zeo_conversion_width(value.magnitude);
    bool inexact = false;
    if (!floating) {
        zeo_wide magnitude = value.magnitude;
        zeo_wide limit = zeo_conversion_mask(width);
        if (value.special != 0) { result.error = 1; return result; }
        if (significant == 0) return result;
        if (value.exponent > 0) {
            if ((int)significant + value.exponent > 128) { result.error = 1; return result; }
            magnitude = zeo_wide_left(magnitude, (unsigned)value.exponent);
        } else magnitude = zeo_conversion_round(magnitude, (unsigned)-value.exponent, value.negative, rounding, &inexact);
        if (is_signed) {
            limit = zeo_wide_left(zeo_wide_make(1, 0), width - 1);
            if (!value.negative) limit = zeo_wide_sub(limit, zeo_wide_make(1, 0));
        }
        result.error = (exact && inexact) || (value.negative && !is_signed && !zeo_wide_zero(magnitude)) || zeo_wide_unsigned_compare(magnitude, limit) > 0;
        result.bits = zeo_wide_and(value.negative ? zeo_wide_negate(magnitude) : magnitude, zeo_conversion_mask(width));
        return result;
    } else {
        unsigned fraction = width == 32 ? 23 : 52;
        int bias = width == 32 ? 127 : 1023;
        int minimum = 1 - bias;
        uint64_t exponent_mask = width == 32 ? 255 : 2047;
        uint64_t sign = value.negative ? UINT64_C(1) << (width - 1) : 0;
        uint64_t infinity = exponent_mask << fraction;
        int highest, scale, shift;
        zeo_wide rounded;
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
        rounded = shift > 0 ? zeo_conversion_round(value.magnitude, (unsigned)shift, value.negative, rounding, &inexact) : zeo_wide_left(value.magnitude, (unsigned)-shift);
        if (zeo_conversion_width(rounded) > fraction + 1) { rounded = zeo_wide_right(rounded, 1); scale++; }
        highest = scale + (int)fraction;
        if (highest > bias) {
            bool to_infinity = rounding == 0 || (rounding == 2 && !value.negative) || (rounding == 3 && value.negative);
            result.error = exact;
            result.bits.lo |= to_infinity ? infinity : infinity - 1;
            return result;
        }
        result.error = exact && inexact;
        if (rounded.lo >= (UINT64_C(1) << fraction)) result.bits.lo |= (uint64_t)(highest + bias) << fraction;
        result.bits.lo |= rounded.lo & zeo_mask(fraction);
        return result;
    }
}
