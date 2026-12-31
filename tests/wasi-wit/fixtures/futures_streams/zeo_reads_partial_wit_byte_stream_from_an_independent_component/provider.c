#include "provider.h"
#include <stdlib.h>
static provider_stream_u8_writer_t writer[2];
static provider_future_result_u32_u32_writer_t terminal_writer;
static uint8_t bytes[4] = { 1, 2, 3, 4 };
static uint8_t bytes_b[3] = { 5, 6, 7 };
static bool writing;
static uint32_t sources;
provider_stream_u8_t exports_provider_source(void) {
  if (sources >= 2) abort();
  return provider_stream_u8_new(&writer[sources++]);
}
uint32_t exports_provider_trigger(void) {
  if (sources != 2) abort();
  provider_waitable_status_t status = provider_stream_u8_write(writer[0], bytes, 4);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED ||
      PROVIDER_WAITABLE_COUNT(status) != 4) abort();
  status = provider_stream_u8_write(writer[1], bytes_b, 3);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED ||
      PROVIDER_WAITABLE_COUNT(status) != 3) abort();
  writing = true;
  return 1;
}
uint32_t exports_provider_finish(void) {
  if (!writing) abort();
  provider_stream_u8_drop_writable(writer[0]);
  provider_stream_u8_drop_writable(writer[1]);
  writing = false;
  return 1;
}
provider_future_result_u32_u32_t exports_provider_terminal(void) {
  return provider_future_result_u32_u32_new(&terminal_writer);
}
uint32_t exports_provider_trigger_terminal(void) {
  provider_result_u32_u32_t result = {0};
  result.is_err = true;
  result.val.err = 7;
  provider_waitable_status_t status = provider_future_result_u32_u32_write(terminal_writer, &result);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED) abort();
  provider_future_result_u32_u32_drop_writable(terminal_writer);
  return 1;
}
