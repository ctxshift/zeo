/* UTF-8 scalar-value validation; no normalization or implicit allocation. */
static inline bool zeo_text_valid(zeo_slice input) {
    uintptr_t i = 0;
    while (i < input.length) {
        uint8_t first = input.data[i++];
        if (first <= 0x7f) continue;
        uintptr_t trailing;
        uint8_t low = 0x80, high = 0xbf;
        if (first >= 0xc2 && first <= 0xdf) trailing = 1;
        else if (first >= 0xe0 && first <= 0xef) {
            trailing = 2;
            if (first == 0xe0) low = 0xa0;
            if (first == 0xed) high = 0x9f;
        } else if (first >= 0xf0 && first <= 0xf4) {
            trailing = 3;
            if (first == 0xf0) low = 0x90;
            if (first == 0xf4) high = 0x8f;
        } else return false;
        if (trailing > input.length - i) return false;
        if (input.data[i] < low || input.data[i] > high) return false;
        ++i;
        while (--trailing != 0) {
            if (input.data[i] < 0x80 || input.data[i] > 0xbf) return false;
            ++i;
        }
    }
    return true;
}
