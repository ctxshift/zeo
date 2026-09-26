#include "service.h"
#include <stdlib.h>

extern uint16_t http_probe_status(void);
extern int32_t http_probe_outbound_enabled(void);

service_callback_code_t exports_wasi_http_handler_handle(exports_wasi_http_handler_own_request_t request) {
  if (http_probe_outbound_enabled()) {
    wasi_http_client_result_own_response_error_code_t ignored = {0};
    wasi_http_client_send(request, &ignored);
    abort();
  }
  wasi_http_types_request_drop_own(request);
  if (http_probe_status() != 200) abort();
  wasi_http_types_future_result_option_own_trailers_error_code_writer_t writer;
  wasi_http_types_future_result_option_own_trailers_error_code_t trailers =
      wasi_http_types_future_result_option_own_trailers_error_code_new(&writer);
  wasi_http_types_tuple2_own_response_future_result_void_error_code_t output;
  wasi_http_types_static_response_new(wasi_http_types_constructor_fields(), NULL, trailers, &output);
  exports_wasi_http_handler_result_own_response_error_code_t response = {
      .is_err = false, .val.ok = output.f0};
  exports_wasi_http_handler_handle_return(response);
  wasi_http_types_result_option_own_trailers_error_code_t empty = {0};
  service_waitable_status_t status =
      wasi_http_types_future_result_option_own_trailers_error_code_write(writer, &empty);
  if (status == SERVICE_WAITABLE_STATUS_BLOCKED) {
    service_waitable_set_t set = service_waitable_set_new();
    service_waitable_join(writer, set);
    service_event_t event;
    service_waitable_set_wait(set, &event);
    if (event.event != SERVICE_EVENT_FUTURE_WRITE || event.waitable != writer) abort();
    wasi_http_types_future_result_option_own_trailers_error_code_drop_writable(writer);
    service_waitable_set_drop(set);
  } else {
    if (SERVICE_WAITABLE_STATE(status) != SERVICE_WAITABLE_COMPLETED) abort();
    wasi_http_types_future_result_option_own_trailers_error_code_drop_writable(writer);
  }
  wasi_http_types_future_result_void_error_code_drop_readable(output.f1);
  return SERVICE_CALLBACK_CODE_EXIT;
}

service_callback_code_t exports_wasi_http_handler_handle_callback(service_event_t *event) {
  (void)event;
  abort();
}
