#include "provider.h"
void exports_demo_shapes_math_add(exports_demo_shapes_math_pair_t *value, exports_demo_shapes_math_pair_t *ret) { ret->x = value->x + 1; ret->y = value->y + 1; }