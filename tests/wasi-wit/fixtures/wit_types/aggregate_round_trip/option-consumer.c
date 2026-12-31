#include "consumer.h"
int32_t exports_consumer_run(int32_t value) { int32_t out = 0; if (demo_sum_ops_bounce(NULL, &out)) return -1; if (!demo_sum_ops_bounce(&value, &out)) return -2; return out; }