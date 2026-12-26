/* Supply the generated translation unit from a program using text.validate. */
#define main zeo_fixture_main
#include "utf8-unit.c"
#undef main
#include <time.h>
#define zeo_text_valid zeo_wit_text_valid
#include "../../../src/codegen/runtime/utf8.c"
#undef zeo_text_valid
static bool (*volatile validate)(zeo_slice) = zeo_text_valid;
int main(void) {
    uint8_t data[16384];
    const size_t sizes[] = {8, 24, 256, sizeof(data)};
    for (size_t k = 0; k < sizeof(sizes) / sizeof(sizes[0]); ++k) {
        size_t n = sizes[k], rounds = 64000000 / n;
        memset(data, 'a', n);
        for (int mixed = 0; mixed <= 1; ++mixed) {
            if (mixed) {
                for (size_t i = 2; i + 1 < n; i += 19) {
                    data[i] = 0xc3;
                    data[i+1] = 0xa9;
                }
            }
            if (!zeo_wit_text_valid((zeo_slice){data, n})) return 2;
            uint8_t last = data[n - 1];
            data[n - 1] = 0xc3;
            if (zeo_wit_text_valid((zeo_slice){data, n}) || validate((zeo_slice){data, n})) return 3;
            data[n - 1] = last;
            clock_t start = clock();
            for (size_t i = 0; i < rounds; ++i) {
                if (!validate((zeo_slice){data, n})) return 1;
            }
            printf("%zu %s: %.2f ns\n", n, mixed ? "mixed" : "ASCII",
                (double)(clock() - start) * 1e9 / CLOCKS_PER_SEC / rounds);
        }
    }
    return 0;
}
