#include "provider.h"
void exports_demo_sum_ops_bounce(exports_demo_sum_ops_pick_t *value, exports_demo_sum_ops_pick_t *ret) { *ret = *value; if (ret->tag == 1) ret->val.number += 1; }