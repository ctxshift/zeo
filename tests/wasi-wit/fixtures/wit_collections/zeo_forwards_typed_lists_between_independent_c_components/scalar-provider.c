#include "provider.h"
#include <stdlib.h>
void exports_demo_arrays_shapes_bounce(provider_list_s32_t *value, provider_list_s32_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++) ret->ptr[i]=value->ptr[i]+1; }