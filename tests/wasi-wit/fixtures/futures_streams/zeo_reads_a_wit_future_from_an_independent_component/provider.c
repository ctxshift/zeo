#include "provider.h"
#include <stdlib.h>
static provider_future_u32_writer_t writer;
static provider_future_result_u32_u32_writer_t result_writer;
static uint32_t value = 41;
static bool writing;
provider_future_u32_t exports_provider_source(void) {
  provider_future_u32_t reader = provider_future_u32_new(&writer);
  return reader;
}
uint32_t exports_provider_trigger(void) {
  provider_waitable_status_t status = provider_future_u32_write(writer, &value);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED) abort();
  writing = true;
  return 1;
}
uint32_t exports_provider_finish(void) {
  if (!writing) abort();
  provider_future_u32_drop_writable(writer);
  writing = false;
  return 1;
}
provider_future_result_u32_u32_t exports_provider_source_result(uint32_t kind) {
  if (kind > 1) abort();
  return provider_future_result_u32_u32_new(&result_writer);
}
uint32_t exports_provider_trigger_result(uint32_t kind) {
  provider_result_u32_u32_t result = {0};
  result.is_err = kind != 0;
  if (result.is_err) result.val.err = 7; else result.val.ok = 40;
  provider_waitable_status_t status = provider_future_result_u32_u32_write(result_writer, &result);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED) abort();
  provider_future_result_u32_u32_drop_writable(result_writer);
  return 1;
}
