#include "provider.h"
bool exports_demo_sum_ops_bounce(int32_t *value, int32_t *ret) { if (!value) return false; *ret = *value + 1; return true; }