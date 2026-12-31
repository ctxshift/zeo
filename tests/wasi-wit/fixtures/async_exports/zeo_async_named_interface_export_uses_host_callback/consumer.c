#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t task;
static uint32_t result;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t status = demo_service_handler_ping(40, &result);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED) {
    exports_consumer_check_return(result);
    return CONSUMER_CALLBACK_CODE_EXIT;
  }
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  set = consumer_waitable_set_new();
  consumer_waitable_join(task, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task) abort();
  consumer_subtask_drop(task);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(result);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
