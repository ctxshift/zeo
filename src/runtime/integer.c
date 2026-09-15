#ifndef CHALK_NATIVE_BASE
#define CHALK_NATIVE_BASE
#include <stdio.h>
#include <stdlib.h>

typedef struct { uint64_t bits; int error; } chalk_number;

static uint64_t chalk_mask(unsigned width) {
    return width == 64 ? UINT64_MAX : (UINT64_C(1) << width) - UINT64_C(1);
}

static int64_t chalk_decode_signed(uint64_t a, unsigned width) {
    uint64_t mask = chalk_mask(width);
    uint64_t maximum = (UINT64_C(1) << (width - 1)) - 1;
    if (a <= maximum) return (int64_t)a;
    return -INT64_C(1) - (int64_t)(mask - a);
}

/* Errors: 1 overflow, 2 division by zero, 3 invalid shift count. */
#endif

static chalk_number CHALK_CALCULATE(unsigned op, uint64_t a, uint64_t b,
                                    unsigned width, bool is_signed) {
    uint64_t mask = chalk_mask(width);
    uint64_t sign = UINT64_C(1) << (width - 1);
    uint64_t maximum = is_signed ? sign - 1 : mask;
    uint64_t result = 0;
    bool negative_a, negative_b;
    uint64_t magnitude_a, magnitude_b;
    int error = 0;
    a &= mask;
    /* Preserve the count's own type/range until count validation. */
    if (op == 5 || op == 6) {
        if (CHALK_CHECK(b >= width)) { chalk_number bad = {0, 3}; return bad; }
    } else {
        b &= mask;
    }
    negative_a = is_signed && (a & sign) != 0;
    negative_b = is_signed && (b & sign) != 0;
    magnitude_a = negative_a ? (UINT64_C(0) - a) & mask : a;
    magnitude_b = negative_b ? (UINT64_C(0) - b) & mask : b;
    switch (op) {
        case 0:
            result = (a + b) & mask;
            error = CHALK_CHECK(is_signed ? (negative_a == negative_b && ((result & sign) != 0) != negative_a) : a > mask - b);
            break;
        case 1:
            result = (a - b) & mask;
            error = CHALK_CHECK(is_signed ? (negative_a != negative_b && ((result & sign) != 0) != negative_a) : a < b);
            break;
        case 2: {
            bool negative = negative_a != negative_b;
            uint64_t limit = negative ? sign : maximum;
            uint64_t product = magnitude_a * magnitude_b;
            result = (negative ? UINT64_C(0) - product : product) & mask;
            error = CHALK_CHECK(magnitude_b != 0 && magnitude_a > limit / magnitude_b);
            break;
        }
        case 3:
        case 4:
            if (CHALK_CHECK(b == 0)) { error = 2; break; }
            if (op == 3) {
                uint64_t quotient = magnitude_a / magnitude_b;
                result = ((negative_a != negative_b) ? UINT64_C(0) - quotient : quotient) & mask;
                error = CHALK_CHECK(is_signed && a == sign && b == mask);
            } else {
                uint64_t remainder = magnitude_a % magnitude_b;
                result = (negative_a ? UINT64_C(0) - remainder : remainder) & mask;
            }
            break;
        case 5:
            result = (a << b) & mask;
            error = CHALK_CHECK(magnitude_a > ((negative_a ? sign : maximum) >> b));
            break;
        case 6:
            result = a >> b;
            if (negative_a && b != 0) result |= mask ^ (mask >> b);
            break;
        case 7: result = a & b; break;
        case 8: result = a | b; break;
        case 9: result = a ^ b; break;
        case 10:
            result = (UINT64_C(0) - a) & mask;
            error = CHALK_CHECK(is_signed ? a == sign : a != 0);
            break;
        case 11: result = (~a) & mask; break;
    }
    { chalk_number value = {result, error}; return value; }
}

#if CHALK_CHECKED
static chalk_number chalk_number_mode(unsigned op, uint64_t a, uint64_t b,
                                      unsigned width, bool is_signed, unsigned mode) {
    chalk_number value = chalk_calculate(op, a, b, width, is_signed);
    if (mode != 0 && value.error == 1) {
        if (mode == 2) {
            uint64_t mask = chalk_mask(width);
            uint64_t sign = UINT64_C(1) << (width - 1);
            bool negative = (a & sign) != 0;
            if (op == 2) negative = negative != ((b & sign) != 0);
            if (op == 10 || op == 3) negative = false;
            value.bits = is_signed ? (negative ? sign : sign - 1) :
                                    ((op == 1 || op == 10) ? 0 : mask);
        }
        value.error = 0;
    }
    return value;
}

static uint64_t chalk_require_number(chalk_number value) {
    if (value.error != 0) {
        fputs(value.error == 1 ? "Chalk panic: integer overflow\n" :
              value.error == 2 ? "Chalk panic: division by zero\n" :
                                 "Chalk panic: invalid shift count\n", stderr);
        fflush(stderr);
        _Exit(101);
    }
    return value.bits;
}
#endif
