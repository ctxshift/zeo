#include "provider.h"
#include <string.h>
void exports_demo_relay_echo_bounce(provider_string_t *value, provider_string_t *ret) { if (value->len == 3 && memcmp(value->ptr, "bad", 3) == 0) { provider_string_dup_n(ret, "\xff", 1); return; } provider_string_dup_n(ret, (const char*)value->ptr, value->len); }