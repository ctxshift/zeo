#include "provider.h"
#include <stdlib.h>
void exports_demo_maps_values_bounce(provider_map_u32_u32_t *value, provider_map_u32_u32_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++){ ret->ptr[i]=value->ptr[i]; ret->ptr[i].value++; } }