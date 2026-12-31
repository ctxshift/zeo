#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <wasi/__generated_wasip3.h>
extern bool zeo_wit_register_waitable(uint32_t, uint32_t, void (*)(void *, uint32_t), void (*)(void *), void *);
extern void zeo_wit_unregister_waitable(uint32_t);
extern void zeo_wit_detach_waitable(uint32_t);
extern void zeo_wit_rejoin_waitable(uint32_t);
typedef struct { wasip3_subtask_t task; uint32_t callbacks; } NativeWait;
static void completed(void *context, uint32_t code) {
    NativeWait *wait = context;
    if (code != WASIP3_SUBTASK_RETURNED && code != WASIP3_SUBTASK_RETURNED_CANCELLED) abort();
    ++wait->callbacks;
}
void *native_wait_start(void) {
    NativeWait *wait = calloc(1, sizeof(*wait));
    if (!wait) abort();
    wasip3_subtask_status_t status = monotonic_clock_wait_for(30000000);
    if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
    wait->task = WASIP3_SUBTASK_HANDLE(status);
    if (!zeo_wit_register_waitable(wait->task, WASIP3_EVENT_SUBTASK, completed, NULL, wait)) abort();
    return wait;
}
bool native_wait_done(void *raw) { return ((NativeWait *)raw)->callbacks != 0; }
void native_wait_cancel(void *raw) {
    NativeWait *wait = raw;
    zeo_wit_detach_waitable(wait->task);
    wasip3_subtask_status_t status = wasip3_subtask_cancel(wait->task);
    switch (WASIP3_SUBTASK_STATE(status)) {
        case WASIP3_SUBTASK_RETURNED:
        case WASIP3_SUBTASK_RETURNED_CANCELLED: ++wait->callbacks; break;
        case WASIP3_SUBTASK_STARTED_CANCELLED:
            zeo_wit_rejoin_waitable(wait->task); break;
        default: abort();
    }
}
uint32_t native_wait_release(void *raw) {
    NativeWait *wait = raw;
    zeo_wit_unregister_waitable(wait->task);
    wasip3_subtask_drop(wait->task);
    uint32_t count = wait->callbacks;
    free(wait);
    return count;
}
