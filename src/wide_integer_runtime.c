#ifndef CHALK_WIDE_BASE
#define CHALK_WIDE_BASE

/* A logical 65..128-bit integer occupies two limbs, independently of packing. */
typedef struct { uint64_t lo, hi; } chalk_wide;
typedef struct { chalk_wide bits; int error; } chalk_wide_number;

static chalk_wide chalk_wide_make(uint64_t lo, uint64_t hi) {
    chalk_wide value = {lo, hi}; return value;
}
static chalk_wide chalk_wide_from_narrow(uint64_t value, bool negative) {
    return chalk_wide_make(value, negative ? UINT64_MAX : 0);
}
static uint64_t chalk_wide_count(chalk_wide value) {
    return value.hi == 0 ? value.lo : UINT64_MAX;
}
static chalk_wide chalk_wide_mask(unsigned width) {
    return chalk_wide_make(UINT64_MAX, chalk_mask(width - 64));
}
static chalk_wide chalk_wide_and(chalk_wide a, chalk_wide b) {
    return chalk_wide_make(a.lo & b.lo, a.hi & b.hi);
}
static chalk_wide chalk_wide_or(chalk_wide a, chalk_wide b) {
    return chalk_wide_make(a.lo | b.lo, a.hi | b.hi);
}
static chalk_wide chalk_wide_xor(chalk_wide a, chalk_wide b) {
    return chalk_wide_make(a.lo ^ b.lo, a.hi ^ b.hi);
}
static bool chalk_wide_zero(chalk_wide a) { return a.lo == 0 && a.hi == 0; }
static int chalk_wide_unsigned_compare(chalk_wide a, chalk_wide b) {
    if (a.hi != b.hi) return a.hi < b.hi ? -1 : 1;
    return a.lo == b.lo ? 0 : a.lo < b.lo ? -1 : 1;
}
static bool chalk_wide_negative(chalk_wide a, unsigned width, bool is_signed) {
    return is_signed && (a.hi & (UINT64_C(1) << (width - 65))) != 0;
}
static int chalk_wide_compare(chalk_wide a, chalk_wide b, unsigned width, bool is_signed) {
    bool negative_a = chalk_wide_negative(a, width, is_signed);
    bool negative_b = chalk_wide_negative(b, width, is_signed);
    if (negative_a != negative_b) return negative_a ? -1 : 1;
    return chalk_wide_unsigned_compare(a, b);
}
static chalk_wide chalk_wide_add(chalk_wide a, chalk_wide b) {
    uint64_t lo = a.lo + b.lo;
    return chalk_wide_make(lo, a.hi + b.hi + (lo < a.lo));
}
static chalk_wide chalk_wide_sub(chalk_wide a, chalk_wide b) {
    return chalk_wide_make(a.lo - b.lo, a.hi - b.hi - (a.lo < b.lo));
}
static chalk_wide chalk_wide_negate(chalk_wide a) {
    return chalk_wide_sub(chalk_wide_make(0, 0), a);
}
/* Internal counts are proven to be in 0..127. */
static chalk_wide chalk_wide_left(chalk_wide a, unsigned count) {
    if (count == 0) return a;
    if (count >= 64) return chalk_wide_make(0, a.lo << (count - 64));
    return chalk_wide_make(a.lo << count, (a.hi << count) | (a.lo >> (64 - count)));
}
static chalk_wide chalk_wide_right(chalk_wide a, unsigned count) {
    if (count == 0) return a;
    if (count >= 64) return chalk_wide_make(a.hi >> (count - 64), 0);
    return chalk_wide_make((a.lo >> count) | (a.hi << (64 - count)), a.hi >> count);
}
static bool chalk_wide_bit(chalk_wide a, unsigned bit) {
    return bit < 64 ? ((a.lo >> bit) & 1) != 0 : ((a.hi >> (bit - 64)) & 1) != 0;
}
static chalk_wide chalk_wide_multiply(chalk_wide a, chalk_wide b) {
    chalk_wide product = {0, 0};
    for (unsigned bit = 0; bit < 128; ++bit) {
        if (chalk_wide_bit(b, bit)) product = chalk_wide_add(product, chalk_wide_left(a, bit));
    }
    return product;
}
/* Restoring division carries the extra remainder bit explicitly. */
static chalk_wide chalk_wide_divide(chalk_wide a, chalk_wide b, chalk_wide *remainder) {
    chalk_wide quotient = {0, 0};
    *remainder = chalk_wide_make(0, 0);
    for (unsigned bit = 128; bit-- > 0;) {
        bool carry = (remainder->hi >> 63) != 0;
        *remainder = chalk_wide_left(*remainder, 1);
        remainder->lo |= chalk_wide_bit(a, bit);
        if (carry || chalk_wide_unsigned_compare(*remainder, b) >= 0) {
            *remainder = chalk_wide_sub(*remainder, b);
            if (bit < 64) quotient.lo |= UINT64_C(1) << bit;
            else quotient.hi |= UINT64_C(1) << (bit - 64);
        }
    }
    return quotient;
}

#endif

static chalk_wide_number CHALK_WIDE_CALCULATE(unsigned op, chalk_wide a, chalk_wide b,
                                               unsigned width, bool is_signed) {
    chalk_wide mask = chalk_wide_mask(width);
    chalk_wide sign = chalk_wide_make(0, UINT64_C(1) << (width - 65));
    chalk_wide maximum = is_signed ? chalk_wide_sub(sign, chalk_wide_make(1, 0)) : mask;
    chalk_wide result = {0, 0};
    int error = 0;
    bool negative_a, negative_b;
    chalk_wide magnitude_a, magnitude_b;
    a = chalk_wide_and(a, mask);
    if (op == 5 || op == 6) {
        if (CHALK_CHECK(b.hi != 0 || b.lo >= width)) { chalk_wide_number bad = {{0, 0}, 3}; return bad; }
    } else b = chalk_wide_and(b, mask);
    negative_a = chalk_wide_negative(a, width, is_signed);
    negative_b = chalk_wide_negative(b, width, is_signed);
    magnitude_a = negative_a ? chalk_wide_and(chalk_wide_negate(a), mask) : a;
    magnitude_b = negative_b ? chalk_wide_and(chalk_wide_negate(b), mask) : b;
    switch (op) {
        case 0:
            result = chalk_wide_and(chalk_wide_add(a, b), mask);
            error = CHALK_CHECK(is_signed ? negative_a == negative_b && chalk_wide_negative(result, width, true) != negative_a : chalk_wide_unsigned_compare(result, a) < 0);
            break;
        case 1:
            result = chalk_wide_and(chalk_wide_sub(a, b), mask);
            error = CHALK_CHECK(is_signed ? negative_a != negative_b && chalk_wide_negative(result, width, true) != negative_a : chalk_wide_unsigned_compare(a, b) < 0);
            break;
        case 2: {
            bool negative = negative_a != negative_b;
            chalk_wide limit = negative ? sign : maximum;
            chalk_wide product = chalk_wide_multiply(magnitude_a, magnitude_b);
            chalk_wide unused;
            result = negative ? chalk_wide_negate(product) : product;
            if (CHALK_CHECK(!chalk_wide_zero(magnitude_b))) error = CHALK_CHECK(chalk_wide_unsigned_compare(magnitude_a, chalk_wide_divide(limit, magnitude_b, &unused)) > 0);
            break;
        }
        case 3:
        case 4: {
            chalk_wide remainder;
            chalk_wide quotient;
            if (CHALK_CHECK(chalk_wide_zero(b))) { error = 2; break; }
            quotient = chalk_wide_divide(magnitude_a, magnitude_b, &remainder);
            if (op == 3) {
                result = negative_a != negative_b ? chalk_wide_negate(quotient) : quotient;
                error = CHALK_CHECK(is_signed && chalk_wide_unsigned_compare(a, sign) == 0 && chalk_wide_unsigned_compare(b, mask) == 0);
            } else result = negative_a ? chalk_wide_negate(remainder) : remainder;
            break;
        }
        case 5:
            result = chalk_wide_left(a, (unsigned)b.lo);
            error = CHALK_CHECK(chalk_wide_unsigned_compare(magnitude_a, chalk_wide_right(negative_a ? sign : maximum, (unsigned)b.lo)) > 0);
            break;
        case 6:
            result = chalk_wide_right(a, (unsigned)b.lo);
            if (negative_a) result = chalk_wide_or(result, chalk_wide_xor(mask, chalk_wide_right(mask, (unsigned)b.lo)));
            break;
        case 7: result = chalk_wide_and(a, b); break;
        case 8: result = chalk_wide_or(a, b); break;
        case 9: result = chalk_wide_xor(a, b); break;
        case 10:
            result = chalk_wide_negate(a);
            error = CHALK_CHECK(is_signed ? chalk_wide_unsigned_compare(a, sign) == 0 : !chalk_wide_zero(a));
            break;
        case 11: result = chalk_wide_xor(a, mask); break;
    }
    { chalk_wide_number value = {chalk_wide_and(result, mask), error}; return value; }
}

#if CHALK_CHECKED
static chalk_wide_number chalk_wide_number_mode(unsigned op, chalk_wide a, chalk_wide b,
                                                unsigned width, bool is_signed, unsigned mode) {
    chalk_wide_number value = chalk_wide_calculate(op, a, b, width, is_signed);
    if (mode != 0 && value.error == 1) {
        if (mode == 2) {
            chalk_wide mask = chalk_wide_mask(width);
            chalk_wide sign = chalk_wide_make(0, UINT64_C(1) << (width - 65));
            bool negative = chalk_wide_negative(a, width, true);
            if (op == 2) negative = negative != chalk_wide_negative(b, width, true);
            if (op == 10 || op == 3) negative = false;
            value.bits = is_signed ? (negative ? sign : chalk_wide_sub(sign, chalk_wide_make(1, 0))) :
                                    ((op == 1 || op == 10) ? chalk_wide_make(0, 0) : mask);
        }
        value.error = 0;
    }
    return value;
}
static chalk_wide chalk_wide_require_number(chalk_wide_number value) {
    chalk_number status = {0, value.error};
    chalk_require_number(status);
    return value.bits;
}
#endif
