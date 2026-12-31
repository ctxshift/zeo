#include "provider.h"
#include <stdlib.h>
static provider_stream_u8_writer_t writer;
static uint32_t acks;
provider_stream_u8_t exports_provider_source(void) { return provider_stream_u8_new(&writer); }
uint32_t exports_provider_ack(void) { provider_stream_u8_drop_writable(writer); return ++acks; }
uint32_t exports_provider_count(void) { return acks; }
