#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t first, second;
static uint32_t first_result, second_result;
static bool first_done, second_done;
consumer_callback_code_t exports_consumer_check(void) {
  demo_resourceasync_handles_own_file_t a = demo_resourceasync_handles_constructor_file(40);
  demo_resourceasync_handles_own_file_t b = demo_resourceasync_handles_constructor_file(50);
  consumer_subtask_status_t x = demo_resourceasync_handles_accept(a, &first_result);
  consumer_subtask_status_t y = demo_resourceasync_handles_accept(b, &second_result);
  if (CONSUMER_SUBTASK_STATE(x) != CONSUMER_SUBTASK_STARTED ||
      CONSUMER_SUBTASK_STATE(y) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(x);
  second = CONSUMER_SUBTASK_HANDLE(y);
  set = consumer_waitable_set_new();
  consumer_waitable_join(first, set);
  y = consumer_subtask_cancel(second);
  if (CONSUMER_SUBTASK_STATE(y) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(second); second_done = true;
  } else if (CONSUMER_SUBTASK_STATE(y) == CONSUMER_SUBTASK_STARTED_CANCELLED) {
    consumer_waitable_join(second, set);
  } else abort();
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK) abort();
  if (event->waitable == first) { if (first_done) abort(); first_done = true; consumer_subtask_drop(first); }
  else if (event->waitable == second) { if (second_done) abort(); second_done = true; consumer_subtask_drop(second); }
  else abort();
  if (!first_done || !second_done) return CONSUMER_CALLBACK_CODE_WAIT(set);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(first_result == 42 && demo_resourceasync_handles_drops() == 2 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
