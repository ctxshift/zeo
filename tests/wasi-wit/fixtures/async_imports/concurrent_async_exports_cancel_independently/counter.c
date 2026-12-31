#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <wasi/__generated_wasip3.h>
extern bool zeo_wit_register_waitable(uint32_t, uint32_t, void (*)(void *, uint32_t), void (*)(void *), void *);
extern void zeo_wit_unregister_waitable(uint32_t);
extern void zeo_wit_detach_waitable(uint32_t);
extern void zeo_wit_rejoin_waitable(uint32_t);
typedef struct { wasip3_subtask_t task; bool registered; bool done; } NativeWait;
static uint32_t drops[2], cancels;
void record_drop(uint32_t id) { if (id == 40) ++drops[0]; else if (id == 50) ++drops[1]; else abort(); }
uint32_t count_drops(uint32_t id) { if (id == 40) return drops[0]; if (id == 50) return drops[1]; abort(); }
uint32_t count_cancels(void) { return cancels; }
static void complete(void *raw, uint32_t code) {
  NativeWait *wait = raw;
  if (code != WASIP3_SUBTASK_RETURNED_CANCELLED) abort();
  wait->done = true;
}
static void cancel(void *raw) {
  NativeWait *wait = raw;
  ++cancels;
  zeo_wit_detach_waitable(wait->task);
  wasip3_subtask_status_t status = wasip3_subtask_cancel(wait->task);
  switch (WASIP3_SUBTASK_STATE(status)) {
    case WASIP3_SUBTASK_RETURNED:
    case WASIP3_SUBTASK_RETURNED_CANCELLED:
      zeo_wit_unregister_waitable(wait->task);
      wait->registered = false;
      wait->done = true;
      break;
    case WASIP3_SUBTASK_STARTED_CANCELLED:
      zeo_wit_rejoin_waitable(wait->task);
      break;
    default: abort();
  }
}
void *native_wait_start(void) {
  NativeWait *wait = calloc(1, sizeof(*wait));
  if (!wait) abort();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(10000000000ULL);
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  wait->task = WASIP3_SUBTASK_HANDLE(status);
  wait->registered = zeo_wit_register_waitable(wait->task, WASIP3_EVENT_SUBTASK, complete, cancel, wait);
  if (!wait->registered) abort();
  return wait;
}
bool native_wait_done(void *raw) { return ((NativeWait *)raw)->done; }
void native_wait_release(void *raw) {
  NativeWait *wait = raw;
  if (!wait->done) abort();
  if (wait->registered) zeo_wit_unregister_waitable(wait->task);
  wasip3_subtask_drop(wait->task);
  free(wait);
}
