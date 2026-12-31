#include "provider.h"
#include <stdlib.h>
void exports_demo_arrays_shapes_bounce(exports_demo_arrays_shapes_list_pair_t *value, exports_demo_arrays_shapes_list_pair_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++){ret->ptr[i]=value->ptr[i];ret->ptr[i].point.x++;ret->ptr[i].point.y++;} }