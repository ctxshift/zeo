#include "provider.h"
#include <wasi/__generated_wasip3.h>
#include <stdlib.h>
static provider_waitable_set_t set;
static wasip3_subtask_t timer;
static uint32_t answer;
static bool cancelled;
provider_callback_code_t exports_provider_add(uint32_t value) {
  answer = value + 1;
  cancelled = false;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(value == 50 ? 10000000000ULL : 1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_provider_add_return(answer);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}

provider_callback_code_t exports_provider_add_callback(provider_event_t *event) {
  if (event->event == PROVIDER_EVENT_CANCEL) {
    cancelled = true;
    provider_waitable_join(timer, 0);
    wasip3_subtask_status_t status = wasip3_subtask_cancel(timer);
    switch (WASIP3_SUBTASK_STATE(status)) {
      case WASIP3_SUBTASK_RETURNED:
      case WASIP3_SUBTASK_RETURNED_CANCELLED: break;
      case WASIP3_SUBTASK_STARTED_CANCELLED:
        provider_waitable_join(timer, set);
        return PROVIDER_CALLBACK_CODE_WAIT(set);
      default: abort();
    }
  } else if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  if (cancelled) provider_task_cancel();
  else exports_provider_add_return(answer);
  return PROVIDER_CALLBACK_CODE_EXIT;
}
