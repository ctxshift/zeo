#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t first, second;
static uint32_t first_result, second_result;
static bool first_done, second_done;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t a = consumer_run(40, &first_result);
  consumer_subtask_status_t b = consumer_run(50, &second_result);
  if (CONSUMER_SUBTASK_STATE(a) != CONSUMER_SUBTASK_STARTED || CONSUMER_SUBTASK_STATE(b) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(a); second = CONSUMER_SUBTASK_HANDLE(b);
  set = consumer_waitable_set_new();
  a = consumer_subtask_cancel(first);
  if (CONSUMER_SUBTASK_STATE(a) == CONSUMER_SUBTASK_RETURNED_CANCELLED) { consumer_subtask_drop(first); first_done = true; }
  else if (CONSUMER_SUBTASK_STATE(a) == CONSUMER_SUBTASK_STARTED_CANCELLED) consumer_waitable_join(first, set);
  else abort();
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
  exports_consumer_check_return(second_result == 52 && consumer_drops(40) == 1 && consumer_drops(50) == 1 && consumer_cancels() == 1 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
