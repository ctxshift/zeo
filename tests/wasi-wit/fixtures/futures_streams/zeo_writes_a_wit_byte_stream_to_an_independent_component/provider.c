#include "provider.h"
#include <stdlib.h>
static provider_stream_u8_t reader;
static uint8_t bytes[8];
uint32_t exports_provider_sink(provider_stream_u8_t input) { reader = input; return 1; }
uint32_t exports_provider_trigger(void) {
  if (provider_stream_u8_read(reader, bytes, 8) != PROVIDER_WAITABLE_STATUS_BLOCKED) abort();
  return 1;
}
uint32_t exports_provider_finish(void) {
  if (bytes[0] != 5 || bytes[1] != 6 || bytes[2] != 7 || bytes[3] != 8) abort();
  provider_waitable_status_t status = provider_stream_u8_cancel_read(reader);
  if (PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_DROPPED ||
      PROVIDER_WAITABLE_COUNT(status) != 4) abort();
  provider_stream_u8_drop_readable(reader);
  return 1;
}
