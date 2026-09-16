#include "manual.h"
int32_t bench_consume(BenchView value) { return value.table->read(value.data); }
int32_t bench_first_impl(const int32_t *value) { return *value; }
int32_t bench_second_impl(const int32_t *value) { return *value + 1; }
