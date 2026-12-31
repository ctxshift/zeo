#include "provider.h"
#include <stdlib.h>
struct exports_demo_resourceprobe_handles_file_t { uint32_t id; };
static uint32_t drop_count;
exports_demo_resourceprobe_handles_own_file_t exports_demo_resourceprobe_handles_constructor_file(uint32_t id) {
    exports_demo_resourceprobe_handles_file_t *file = malloc(sizeof(*file));
    if (!file) abort();
    file->id = id;
    return exports_demo_resourceprobe_handles_file_new(file);
}

bool exports_demo_resourceprobe_handles_open(uint32_t id, exports_demo_resourceprobe_handles_own_file_t *ret, uint32_t *err) {
    if (id == 0) { *err = 7; return false; }
    *ret = exports_demo_resourceprobe_handles_constructor_file(id);
    return true;
}
uint32_t exports_demo_resourceprobe_handles_method_file_read(exports_demo_resourceprobe_handles_borrow_file_t file) { return file->id; }
uint32_t exports_demo_resourceprobe_handles_take(exports_demo_resourceprobe_handles_own_file_t file) {
    uint32_t id = exports_demo_resourceprobe_handles_file_rep(file)->id;
    exports_demo_resourceprobe_handles_file_drop_own(file);
    return id;
}
uint32_t exports_demo_resourceprobe_handles_inspect(exports_demo_resourceprobe_handles_result_own_file_u32_t *value) {
    if (value->is_err) return value->val.err;
    uint32_t id = exports_demo_resourceprobe_handles_file_rep(value->val.ok)->id;
    exports_demo_resourceprobe_handles_file_drop_own(value->val.ok);
    return id;
}
uint32_t exports_demo_resourceprobe_handles_hold(exports_demo_resourceprobe_handles_holder_t *value) {
    uint32_t id = exports_demo_resourceprobe_handles_file_rep(value->file)->id;
    exports_demo_resourceprobe_handles_file_drop_own(value->file);
    return id + value->marker;
}
void exports_demo_resourceprobe_handles_choose(exports_demo_resourceprobe_handles_choice_t *value, exports_demo_resourceprobe_handles_choice_t *ret) { *ret = *value; }
uint32_t exports_demo_resourceprobe_handles_drops(void) { return drop_count; }
void exports_demo_resourceprobe_handles_file_destructor(exports_demo_resourceprobe_handles_file_t *file) { ++drop_count; free(file); }
