#include "provider.h"
#include <wasi/__generated_wasip3.h>
#include <stdlib.h>
static provider_waitable_set_t set;
static wasip3_subtask_t timer;
static uint32_t answer;
provider_callback_code_t exports_demo_asyncimport_math_add(uint32_t value) {
  answer = value + 1;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_demo_asyncimport_math_add_return(answer);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_add_callback(provider_event_t *event) {
  if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  exports_demo_asyncimport_math_add_return(answer);
  return PROVIDER_CALLBACK_CODE_EXIT;
}
static exports_demo_asyncimport_math_result_u32_u32_t computed;
provider_callback_code_t exports_demo_asyncimport_math_compute(uint32_t value) {
  computed.is_err = value == 50;
  if (computed.is_err) computed.val.err = 7; else computed.val.ok = value + 1;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_demo_asyncimport_math_compute_return(computed);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_compute_callback(provider_event_t *event) {
  if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  exports_demo_asyncimport_math_compute_return(computed);
  return PROVIDER_CALLBACK_CODE_EXIT;
}
struct exports_demo_asyncimport_math_token_t { uint32_t id; };
static uint32_t drop_count;
static exports_demo_asyncimport_math_own_token_t pending_token;
static bool token_cancelled;
static bool backpressure_enabled;
provider_callback_code_t exports_demo_asyncimport_math_enable(void) {
  if (backpressure_enabled) abort();
  wasip3_backpressure_inc();
  backpressure_enabled = true;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(100000000);
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  exports_demo_asyncimport_math_enable_return();
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_enable_callback(provider_event_t *event) {
  if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  wasip3_backpressure_dec();
  backpressure_enabled = false;
  return PROVIDER_CALLBACK_CODE_EXIT;
}
exports_demo_asyncimport_math_own_token_t exports_demo_asyncimport_math_constructor_token(uint32_t id) {
  exports_demo_asyncimport_math_token_t *token = malloc(sizeof(*token));
  if (!token) abort();
  token->id = id;
  return exports_demo_asyncimport_math_token_new(token);
}
uint32_t exports_demo_asyncimport_math_method_token_read(exports_demo_asyncimport_math_borrow_token_t token) { return token->id; }
uint32_t exports_demo_asyncimport_math_drops(void) { return drop_count; }
void exports_demo_asyncimport_math_token_destructor(exports_demo_asyncimport_math_token_t *token) { ++drop_count; free(token); }
provider_callback_code_t exports_demo_asyncimport_math_move_token(exports_demo_asyncimport_math_own_token_t token) {
  uint32_t id = exports_demo_asyncimport_math_token_rep(token)->id;
  if (id != 11 && id != 22) abort();
  pending_token = token;
  token_cancelled = false;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(id == 22 ? 10000000000ULL : 1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_demo_asyncimport_math_move_token_return(pending_token);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_move_token_callback(provider_event_t *event) {
  if (event->event == PROVIDER_EVENT_CANCEL) {
    token_cancelled = true;
    provider_waitable_join(timer, 0);
    wasip3_subtask_status_t status = wasip3_subtask_cancel(timer);
    if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_STARTED_CANCELLED) {
      provider_waitable_join(timer, set);
      return PROVIDER_CALLBACK_CODE_WAIT(set);
    }
    if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_RETURNED_CANCELLED &&
        WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_RETURNED) abort();
  } else if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  if (token_cancelled) {
    exports_demo_asyncimport_math_token_drop_own(pending_token);
    provider_task_cancel();
  } else exports_demo_asyncimport_math_move_token_return(pending_token);
  return PROVIDER_CALLBACK_CODE_EXIT;
}
