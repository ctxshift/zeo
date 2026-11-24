/*
 * Build wrapper for the unmodified LZ4 v1.11.1 implementation.
 *
 * Zeo compiles host C sources with `-std=c11 -pedantic-errors` on GCC/Clang
 * and `/std:c11 /TC` on MSVC. Suppression guards keep upstream `lz4.c`
 * completely unmodified under strict C11 warnings.
 */
#if defined(__GNUC__) || defined(__clang__)
#  pragma GCC diagnostic push
#  pragma GCC diagnostic ignored "-Wpedantic"
#  pragma GCC diagnostic ignored "-Wunused-function"
#  pragma GCC diagnostic ignored "-Wsign-compare"
#endif

#include "../vendor/lz4/lz4.c"

#if defined(__GNUC__) || defined(__clang__)
#  pragma GCC diagnostic pop
#endif
