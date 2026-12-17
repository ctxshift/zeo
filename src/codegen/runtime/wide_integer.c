#ifndef ZEO_WIDE_BASE
#define ZEO_WIDE_BASE

/* A logical 65..128-bit integer occupies two limbs, independently of packing. */
typedef struct { uint64_t lo, hi; } zeo_wide;
typedef struct { zeo_wide bits; int error; } zeo_wide_number;

ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_make(uint64_t lo, uint64_t hi) {
    zeo_wide value = {lo, hi}; return value;
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_from_narrow(uint64_t value, bool negative) {
    return zeo_wide_make(value, negative ? UINT64_MAX : 0);
}
ZEO_MAYBE_UNUSED static uint64_t zeo_wide_count(zeo_wide value) {
    return value.hi == 0 ? value.lo : UINT64_MAX;
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_mask(unsigned width) {
    return zeo_wide_make(UINT64_MAX, zeo_mask(width - 64));
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_and(zeo_wide a, zeo_wide b) {
    return zeo_wide_make(a.lo & b.lo, a.hi & b.hi);
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_or(zeo_wide a, zeo_wide b) {
    return zeo_wide_make(a.lo | b.lo, a.hi | b.hi);
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_xor(zeo_wide a, zeo_wide b) {
    return zeo_wide_make(a.lo ^ b.lo, a.hi ^ b.hi);
}
ZEO_MAYBE_UNUSED static bool zeo_wide_zero(zeo_wide a) { return a.lo == 0 && a.hi == 0; }
ZEO_MAYBE_UNUSED static int zeo_wide_unsigned_compare(zeo_wide a, zeo_wide b) {
    if (a.hi != b.hi) return a.hi < b.hi ? -1 : 1;
    return a.lo == b.lo ? 0 : a.lo < b.lo ? -1 : 1;
}
ZEO_MAYBE_UNUSED static bool zeo_wide_negative(zeo_wide a, unsigned width, bool is_signed) {
    return is_signed && (a.hi & (UINT64_C(1) << (width - 65))) != 0;
}
ZEO_MAYBE_UNUSED static int zeo_wide_compare(zeo_wide a, zeo_wide b, unsigned width, bool is_signed) {
    bool negative_a = zeo_wide_negative(a, width, is_signed);
    bool negative_b = zeo_wide_negative(b, width, is_signed);
    if (negative_a != negative_b) return negative_a ? -1 : 1;
    return zeo_wide_unsigned_compare(a, b);
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_add(zeo_wide a, zeo_wide b) {
    uint64_t lo = a.lo + b.lo;
    return zeo_wide_make(lo, a.hi + b.hi + (lo < a.lo));
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_sub(zeo_wide a, zeo_wide b) {
    return zeo_wide_make(a.lo - b.lo, a.hi - b.hi - (a.lo < b.lo));
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_negate(zeo_wide a) {
    return zeo_wide_sub(zeo_wide_make(0, 0), a);
}
/* Internal counts are proven to be in 0..127. */
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_left(zeo_wide a, unsigned count) {
    if (count == 0) return a;
    if (count >= 64) return zeo_wide_make(0, a.lo << (count - 64));
    return zeo_wide_make(a.lo << count, (a.hi << count) | (a.lo >> (64 - count)));
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_right(zeo_wide a, unsigned count) {
    if (count == 0) return a;
    if (count >= 64) return zeo_wide_make(a.hi >> (count - 64), 0);
    return zeo_wide_make((a.lo >> count) | (a.hi << (64 - count)), a.hi >> count);
}
ZEO_MAYBE_UNUSED static bool zeo_wide_bit(zeo_wide a, unsigned bit) {
    return bit < 64 ? ((a.lo >> bit) & 1) != 0 : ((a.hi >> (bit - 64)) & 1) != 0;
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_multiply(zeo_wide a, zeo_wide b) {
    zeo_wide product = {0, 0};
    for (unsigned bit = 0; bit < 128; ++bit) {
        if (zeo_wide_bit(b, bit)) product = zeo_wide_add(product, zeo_wide_left(a, bit));
    }
    return product;
}
/* Restoring division carries the extra remainder bit explicitly. */
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_divide(zeo_wide a, zeo_wide b, zeo_wide *remainder) {
    zeo_wide quotient = {0, 0};
    *remainder = zeo_wide_make(0, 0);
    for (unsigned bit = 128; bit-- > 0;) {
        bool carry = (remainder->hi >> 63) != 0;
        *remainder = zeo_wide_left(*remainder, 1);
        remainder->lo |= zeo_wide_bit(a, bit);
        if (carry || zeo_wide_unsigned_compare(*remainder, b) >= 0) {
            *remainder = zeo_wide_sub(*remainder, b);
            if (bit < 64) quotient.lo |= UINT64_C(1) << bit;
            else quotient.hi |= UINT64_C(1) << (bit - 64);
        }
    }
    return quotient;
}

#endif

ZEO_MAYBE_UNUSED static zeo_wide_number ZEO_WIDE_CALCULATE(unsigned op, zeo_wide a, zeo_wide b,
                                               unsigned width, bool is_signed) {
    zeo_wide mask = zeo_wide_mask(width);
    zeo_wide sign = zeo_wide_make(0, UINT64_C(1) << (width - 65));
    zeo_wide maximum = is_signed ? zeo_wide_sub(sign, zeo_wide_make(1, 0)) : mask;
    zeo_wide result = {0, 0};
    int error = 0;
    bool negative_a, negative_b;
    zeo_wide magnitude_a, magnitude_b;
    a = zeo_wide_and(a, mask);
    if (op == 5 || op == 6) {
        if (ZEO_CHECK(b.hi != 0 || b.lo >= width)) { zeo_wide_number bad = {{0, 0}, 3}; return bad; }
    } else b = zeo_wide_and(b, mask);
    negative_a = zeo_wide_negative(a, width, is_signed);
    negative_b = zeo_wide_negative(b, width, is_signed);
    magnitude_a = negative_a ? zeo_wide_and(zeo_wide_negate(a), mask) : a;
    magnitude_b = negative_b ? zeo_wide_and(zeo_wide_negate(b), mask) : b;
    switch (op) {
        case 0:
            result = zeo_wide_and(zeo_wide_add(a, b), mask);
            error = ZEO_CHECK(is_signed ? negative_a == negative_b && zeo_wide_negative(result, width, true) != negative_a : zeo_wide_unsigned_compare(result, a) < 0);
            break;
        case 1:
            result = zeo_wide_and(zeo_wide_sub(a, b), mask);
            error = ZEO_CHECK(is_signed ? negative_a != negative_b && zeo_wide_negative(result, width, true) != negative_a : zeo_wide_unsigned_compare(a, b) < 0);
            break;
        case 2: {
            bool negative = negative_a != negative_b;
            zeo_wide limit = negative ? sign : maximum;
            zeo_wide product = zeo_wide_multiply(magnitude_a, magnitude_b);
            zeo_wide unused = {0, 0};
            (void)limit;
            (void)unused;
            result = negative ? zeo_wide_negate(product) : product;
            if (ZEO_CHECK(!zeo_wide_zero(magnitude_b))) error = ZEO_CHECK(zeo_wide_unsigned_compare(magnitude_a, zeo_wide_divide(limit, magnitude_b, &unused)) > 0);
            break;
        }
        case 3:
        case 4: {
            zeo_wide remainder;
            zeo_wide quotient;
            if (ZEO_CHECK(zeo_wide_zero(b))) { error = 2; break; }
            quotient = zeo_wide_divide(magnitude_a, magnitude_b, &remainder);
            if (op == 3) {
                result = negative_a != negative_b ? zeo_wide_negate(quotient) : quotient;
                error = ZEO_CHECK(is_signed && zeo_wide_unsigned_compare(a, sign) == 0 && zeo_wide_unsigned_compare(b, mask) == 0);
            } else result = negative_a ? zeo_wide_negate(remainder) : remainder;
            break;
        }
        case 5:
            result = zeo_wide_left(a, (unsigned)b.lo);
            error = ZEO_CHECK(zeo_wide_unsigned_compare(magnitude_a, zeo_wide_right(negative_a ? sign : maximum, (unsigned)b.lo)) > 0);
            break;
        case 6:
            result = zeo_wide_right(a, (unsigned)b.lo);
            if (negative_a) result = zeo_wide_or(result, zeo_wide_xor(mask, zeo_wide_right(mask, (unsigned)b.lo)));
            break;
        case 7: result = zeo_wide_and(a, b); break;
        case 8: result = zeo_wide_or(a, b); break;
        case 9: result = zeo_wide_xor(a, b); break;
        case 10:
            result = zeo_wide_negate(a);
            error = ZEO_CHECK(is_signed ? zeo_wide_unsigned_compare(a, sign) == 0 : !zeo_wide_zero(a));
            break;
        case 11: result = zeo_wide_xor(a, mask); break;
    }
    { zeo_wide_number value = {zeo_wide_and(result, mask), error}; return value; }
}

#if ZEO_CHECKED
ZEO_MAYBE_UNUSED static zeo_wide_number zeo_wide_number_mode(unsigned op, zeo_wide a, zeo_wide b,
                                                unsigned width, bool is_signed, unsigned mode) {
    zeo_wide_number value = zeo_wide_calculate(op, a, b, width, is_signed);
    if (mode != 0 && value.error == 1) {
        if (mode == 2) {
            zeo_wide mask = zeo_wide_mask(width);
            zeo_wide sign = zeo_wide_make(0, UINT64_C(1) << (width - 65));
            bool negative = zeo_wide_negative(a, width, true);
            if (op == 2) negative = negative != zeo_wide_negative(b, width, true);
            if (op == 10 || op == 3) negative = false;
            value.bits = is_signed ? (negative ? sign : zeo_wide_sub(sign, zeo_wide_make(1, 0))) :
                                    ((op == 1 || op == 10) ? zeo_wide_make(0, 0) : mask);
        }
        value.error = 0;
    }
    return value;
}
ZEO_MAYBE_UNUSED static zeo_wide zeo_wide_require_number(zeo_wide_number value, const char *file, int line) {
    zeo_number status = {0, value.error};
    zeo_require_number(status, file, line);
    return value.bits;
}
#endif
