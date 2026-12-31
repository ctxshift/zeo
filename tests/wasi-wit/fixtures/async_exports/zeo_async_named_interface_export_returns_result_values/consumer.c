#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t first, second;
static demo_asyncresult_handler_result_u32_u32_t ok, err;
static bool first_done, second_done;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t a = demo_asyncresult_handler_ping(40, &ok);
  consumer_subtask_status_t b = demo_asyncresult_handler_ping(0, &err);
  if (CONSUMER_SUBTASK_STATE(a) != CONSUMER_SUBTASK_STARTED ||
      CONSUMER_SUBTASK_STATE(b) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(a);
  second = CONSUMER_SUBTASK_HANDLE(b);
  set = consumer_waitable_set_new();
  consumer_waitable_join(first, set);
  consumer_waitable_join(second, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK) abort();
  if (event->waitable == first) { if (first_done) abort(); first_done = true; consumer_subtask_drop(first); }
  else if (event->waitable == second) { if (second_done) abort(); second_done = true; consumer_subtask_drop(second); }
  else abort();
  if (!first_done || !second_done) return CONSUMER_CALLBACK_CODE_WAIT(set);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(!ok.is_err && ok.val.ok == 42 && err.is_err && err.val.err == 7 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
