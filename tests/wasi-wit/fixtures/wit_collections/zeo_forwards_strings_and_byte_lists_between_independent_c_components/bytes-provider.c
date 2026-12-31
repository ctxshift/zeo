#include "provider.h"
#include <stdlib.h>
#include <string.h>
void exports_demo_relay_echo_bounce(provider_list_u8_t *value, provider_list_u8_t *ret) { ret->len=value->len; ret->ptr=value->len ? malloc(value->len) : NULL; if(value->len) memcpy(ret->ptr,value->ptr,value->len); }