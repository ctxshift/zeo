#include "consumer.h"
#include <stdlib.h>
static consumer_subtask_t task;
static consumer_waitable_set_t set;
static uint32_t result;
static uint32_t stage;
static consumer_callback_code_t finished(void) {
  exports_consumer_check_return(consumer_drops() == 2 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
static consumer_callback_code_t begin(uint32_t mode) {
  stage = mode;
  consumer_subtask_status_t status = consumer_cancel_run(mode, &result);
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  status = consumer_subtask_cancel(task);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(task);
    return mode == 0 ? begin(1) : finished();
  }
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED_CANCELLED) abort();
  set = consumer_waitable_set_new();
  consumer_waitable_join(task, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check(void) { return begin(0); }
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task) abort();
  consumer_subtask_drop(task);
  consumer_waitable_set_drop(set);
  return stage == 0 ? begin(1) : finished();
}
