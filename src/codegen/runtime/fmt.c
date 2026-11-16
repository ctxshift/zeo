/* Freestanding-safe formatting primitives (zero libc dependency). */
static inline bool zeo_fmt_u64(uint64_t value, zeo_slice_mut buf, uintptr_t *out_len) {
    uint8_t tmp[20];
    uintptr_t n = 0;
    if (value == 0) {
        tmp[n++] = '0';
    } else {
        uint64_t v = value;
        while (v > 0) {
            tmp[n++] = (uint8_t)('0' + (v % 10));
            v /= 10;
        }
    }
    if (n > buf.length) return false;
    for (uintptr_t i = 0; i < n; ++i) {
        buf.data[i] = tmp[n - 1 - i];
    }
    *out_len = n;
    return true;
}

static inline bool zeo_fmt_i64(int64_t value, zeo_slice_mut buf, uintptr_t *out_len) {
    bool neg = value < 0;
    uint64_t mag = neg ? ((uint64_t)(-(value + 1)) + 1ULL) : (uint64_t)value;
    uint8_t tmp[20];
    uintptr_t n = 0;
    if (mag == 0) {
        tmp[n++] = '0';
    } else {
        while (mag > 0) {
            tmp[n++] = (uint8_t)('0' + (mag % 10));
            mag /= 10;
        }
    }
    uintptr_t total = n + (neg ? 1 : 0);
    if (total > buf.length) return false;
    uintptr_t pos = 0;
    if (neg) {
        buf.data[pos++] = '-';
    }
    for (uintptr_t i = 0; i < n; ++i) {
        buf.data[pos++] = tmp[n - 1 - i];
    }
    *out_len = total;
    return true;
}

static inline bool zeo_fmt_usize(uintptr_t value, zeo_slice_mut buf, uintptr_t *out_len) {
    return zeo_fmt_u64((uint64_t)value, buf, out_len);
}

static inline bool zeo_fmt_hex_u64(uint64_t value, zeo_slice_mut buf, uintptr_t *out_len) {
    static char const hex_digits[] = "0123456789abcdef";
    uint8_t tmp[16];
    uintptr_t n = 0;
    if (value == 0) {
        tmp[n++] = '0';
    } else {
        uint64_t v = value;
        while (v > 0) {
            tmp[n++] = (uint8_t)hex_digits[v & 0xfU];
            v >>= 4;
        }
    }
    if (n > buf.length) return false;
    for (uintptr_t i = 0; i < n; ++i) {
        buf.data[i] = tmp[n - 1 - i];
    }
    *out_len = n;
    return true;
}

static inline bool zeo_fmt_bool(bool value, zeo_slice_mut buf, uintptr_t *out_len) {
    if (value) {
        if (buf.length < 4) return false;
        buf.data[0] = 't';
        buf.data[1] = 'r';
        buf.data[2] = 'u';
        buf.data[3] = 'e';
        *out_len = 4;
        return true;
    }
    if (buf.length < 5) return false;
    buf.data[0] = 'f';
    buf.data[1] = 'a';
    buf.data[2] = 'l';
    buf.data[3] = 's';
    buf.data[4] = 'e';
    *out_len = 5;
    return true;
}

static inline bool zeo_fmt_write_text(zeo_slice_mut dst, uintptr_t offset, zeo_slice text, uintptr_t *out_offset) {
    if (offset > dst.length || text.length > dst.length - offset) return false;
    for (uintptr_t i = 0; i < text.length; ++i) {
        dst.data[offset + i] = text.data[i];
    }
    *out_offset = offset + text.length;
    return true;
}

static inline bool zeo_fmt_f64(double value, uint8_t decimals, zeo_slice_mut buf, uintptr_t *out_len) {
    uint64_t bits = 0;
    memcpy(&bits, &value, sizeof(bits));
    bool sign = (bits >> 63) != 0;
    uint64_t exp = (bits >> 52) & 0x7ffULL;
    uint64_t frac = bits & 0x000fffffffffffffULL;

    if (exp == 0x7ffULL) {
        if (frac != 0) {
            if (buf.length < 3) return false;
            buf.data[0] = 'N';
            buf.data[1] = 'a';
            buf.data[2] = 'N';
            *out_len = 3;
            return true;
        }
        if (sign) {
            if (buf.length < 4) return false;
            buf.data[0] = '-';
            buf.data[1] = 'I';
            buf.data[2] = 'n';
            buf.data[3] = 'f';
            *out_len = 4;
            return true;
        }
        if (buf.length < 3) return false;
        buf.data[0] = 'I';
        buf.data[1] = 'n';
        buf.data[2] = 'f';
        *out_len = 3;
        return true;
    }

    if (sign) {
        value = -value;
    }

    if (value >= 18446744073709551616.0) {
        uintptr_t extra_zeros = 0;
        double scaled = value;
        while (scaled >= 1e18) {
            scaled /= 10.0;
            extra_zeros += 1;
        }
        uint64_t lead = (uint64_t)(scaled + 0.5);
        uint8_t lead_tmp[20];
        uintptr_t lead_len = 0;
        while (lead > 0) {
            lead_tmp[lead_len++] = (uint8_t)('0' + (lead % 10));
            lead /= 10;
        }
        uintptr_t total = (sign ? 1 : 0) + lead_len + extra_zeros + (decimals > 0 ? 1 + (uintptr_t)decimals : 0);
        if (total > buf.length) return false;
        uintptr_t pos = 0;
        if (sign) buf.data[pos++] = '-';
        for (uintptr_t i = 0; i < lead_len; ++i) {
            buf.data[pos++] = lead_tmp[lead_len - 1 - i];
        }
        for (uintptr_t i = 0; i < extra_zeros; ++i) {
            buf.data[pos++] = '0';
        }
        if (decimals > 0) {
            buf.data[pos++] = '.';
            for (uint8_t i = 0; i < decimals; ++i) {
                buf.data[pos++] = '0';
            }
        }
        *out_len = total;
        return true;
    }

    uint8_t eff_dec = decimals <= 18 ? decimals : 18;
    uint64_t int_part = (uint64_t)value;
    double rem = value - (double)int_part;
    uint64_t frac_part = 0;
    if (eff_dec == 0) {
        if (rem >= 0.5) {
            int_part += 1;
        }
    } else {
        uint64_t pow10 = 1;
        for (uint8_t i = 0; i < eff_dec; ++i) {
            pow10 *= 10;
        }
        frac_part = (uint64_t)(rem * (double)pow10 + 0.5);
        if (frac_part >= pow10) {
            frac_part -= pow10;
            int_part += 1;
        }
    }

    uint8_t int_tmp[20];
    uintptr_t int_len = 0;
    if (int_part == 0) {
        int_tmp[int_len++] = '0';
    } else {
        uint64_t v = int_part;
        while (v > 0) {
            int_tmp[int_len++] = (uint8_t)('0' + (v % 10));
            v /= 10;
        }
    }

    uintptr_t total = (sign ? 1 : 0) + int_len + (decimals > 0 ? 1 + (uintptr_t)decimals : 0);
    if (total > buf.length) return false;

    uintptr_t pos = 0;
    if (sign) {
        buf.data[pos++] = '-';
    }
    for (uintptr_t i = 0; i < int_len; ++i) {
        buf.data[pos++] = int_tmp[int_len - 1 - i];
    }
    if (decimals > 0) {
        buf.data[pos++] = '.';
        for (uintptr_t i = eff_dec; i > 0; --i) {
            buf.data[pos + i - 1] = (uint8_t)('0' + (frac_part % 10));
            frac_part /= 10;
        }
        pos += eff_dec;
        for (uint8_t i = eff_dec; i < decimals; ++i) {
            buf.data[pos++] = '0';
        }
    }
    *out_len = total;
    return true;
}
