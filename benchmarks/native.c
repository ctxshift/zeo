#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <errno.h>
#include "manual.h"
#ifdef _WIN32
#include <windows.h>
static double now(void) { LARGE_INTEGER tick, frequency; QueryPerformanceCounter(&tick); QueryPerformanceFrequency(&frequency); return (double)tick.QuadPart / (double)frequency.QuadPart; }
#else
#include <time.h>
static double now(void) { struct timespec tick; if (clock_gettime(CLOCK_MONOTONIC, &tick) != 0) abort(); return (double)tick.tv_sec + (double)tick.tv_nsec / 1000000000.0; }
#endif
static double started;
static int32_t input(const char *name, int32_t minimum, int32_t maximum) {
    const char *text = getenv(name);
    char *end;
    if (!text || !*text) abort();
    errno = 0;
    long value = strtol(text, &end, 10);
    if (errno || *end || value < minimum || value > maximum) abort();
    return (int32_t)value;
}
int32_t bench_seed(void) { return input("ZEO_BENCH_SEED", 0, 1000); }
int32_t bench_rounds(void) { return input("ZEO_BENCH_ROUNDS", 1, 100000000); }
int32_t bench_variant(void) { return input("ZEO_BENCH_VARIANT", 0, 4); }
void bench_begin(void) { started = now(); }
int32_t bench_end(int32_t checksum) {
    double seconds = now() - started;
    int32_t expected = input("ZEO_BENCH_EXPECTED", INT32_MIN, INT32_MAX);
    printf("{\"runtime_seconds\":%.9f,\"checksum\":%d,\"expected\":%d}\n", seconds, checksum, expected);
    return checksum == expected ? 42 : 1;
}
