#include <stdint.h>
typedef struct { int32_t (*read)(const void *); } BenchTable;
typedef struct { const void *data; const BenchTable *table; } BenchView;
int32_t bench_consume(BenchView value);
int32_t bench_first_impl(const int32_t *value);
int32_t bench_second_impl(const int32_t *value);
