#include "app.h"
#include <wasi/__generated_wasip3.h>
#include <stdlib.h>

static app_waitable_set_t set;
static wasip3_subtask_t timer;

app_callback_code_t exports_app_run(void) {
    set = app_waitable_set_new();
    wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000);
    if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
        app_waitable_set_drop(set);
        exports_app_run_return(42);
        return APP_CALLBACK_CODE_EXIT;
    }
    if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
    timer = WASIP3_SUBTASK_HANDLE(status);
    app_waitable_join(timer, set);
    return APP_CALLBACK_CODE_WAIT(set);
}

app_callback_code_t exports_app_run_callback(app_event_t *event) {
    if (event->event != APP_EVENT_SUBTASK || event->waitable != timer) abort();
    app_subtask_drop(timer);
    app_waitable_set_drop(set);
    exports_app_run_return(42);
    return APP_CALLBACK_CODE_EXIT;
}
