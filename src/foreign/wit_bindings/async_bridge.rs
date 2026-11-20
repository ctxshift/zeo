use super::Prepared;
use super::c_import::{binding_c_type, result_c_type};
use super::model::{Function, Shape, c_type, resource_type};
use crate::check;
use std::fmt::Write as _;

pub(super) fn async_scalar_export_bridge(
    bindings: &Prepared,
    function: &Function,
    implementation: &check::Function,
    world_c: &str,
) -> String {
    let frame = format!("{}_frame", implementation.symbol);
    let mut source = format!(
        "extern bool {}_poll({frame} *zeo_frame);\n",
        implementation.symbol
    );
    let state = format!("{}_state", function.binder_name);
    let returned = if let Some((ok, _)) = function.result.shape.result() {
        let result = result_c_type(bindings, function, &function.result, true);
        if let Some((resource, _)) =
            resource_type(bindings, ok).filter(|(resource, _)| resource.exported)
        {
            let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
            format!(
                "  if (zeo_frame->result.tag > 1) abort();\n  {result} value = {{0}}; value.is_err = zeo_frame->result.tag == 1; if (value.is_err) value.val.err = zeo_frame->result.payload.v1.f0; else {{ {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort(); rep->value = zeo_frame->result.payload.v0.f0; rep->transferred = false; value.val.ok = {stem}_new(rep); }}\n  {}_return(value);\n",
                function.binder_name
            )
        } else {
            format!(
                "  if (zeo_frame->result.tag > 1) abort();\n  {result} value = {{0}}; value.is_err = zeo_frame->result.tag == 1; if (value.is_err) value.val.err = zeo_frame->result.payload.v1.f0; else value.val.ok = zeo_frame->result.payload.v0.f0;\n  {}_return(value);\n",
                function.binder_name
            )
        }
    } else if matches!(function.result.shape, Shape::Void) {
        format!("  {}_return();\n", function.binder_name)
    } else {
        format!("  {}_return(zeo_frame->result);\n", function.binder_name)
    };
    // WASI SDK C TLS is scoped to the implicit component thread and survives
    // stackless callback turns, including cancellation events with no handle.
    let _ = writeln!(
        source,
        "typedef struct {state} {{ app_waitable_set_t set; wasip3_subtask_t timer; bool cancelled; {frame} frame; }} {state};\nstatic _Thread_local {state} *{state}_current;\nstatic void {state}_drop({state} *entry) {{ if ({state}_current != entry) abort(); {state}_current = NULL; app_waitable_set_drop(entry->set); free(entry); }}\nstatic app_callback_code_t {state}_wait({state} *entry) {{ if (entry->timer || zeo_wit_pending(&entry->set)) return APP_CALLBACK_CODE_WAIT(entry->set); wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000); if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) return APP_CALLBACK_CODE_YIELD; if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort(); entry->timer = WASIP3_SUBTASK_HANDLE(status); app_waitable_join(entry->timer, entry->set); return APP_CALLBACK_CODE_WAIT(entry->set); }}"
    );
    let _ = writeln!(
        source,
        "app_callback_code_t {}({}) {{\n  if ({state}_current) abort();\n  {state} *entry = calloc(1, sizeof(*entry)); if (!entry) abort();\n  entry->set = app_waitable_set_new();\n  {state}_current = entry;\n  {frame} *zeo_frame = &entry->frame;",
        function.binder_name,
        function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{} p{index}", binding_c_type(bindings, ty, true)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (index, (id, _)) in implementation.parameters.iter().enumerate() {
        if let Some((resource, _)) = resource_type(bindings, &function.parameters[index]) {
            let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
            let _ = writeln!(
                source,
                "  {stem}_t* rep{index} = {stem}_rep(p{index}); if (!rep{index}) abort(); zeo_frame->zeo_v{id} = rep{index}->value; rep{index}->transferred = true; {}(p{index});",
                resource.drop_c
            );
        } else {
            let _ = writeln!(source, "  zeo_frame->zeo_v{id} = p{index};");
        }
    }
    let _ = writeln!(
        source,
        "  zeo_wit_current_set = &entry->set; bool ready = {}_poll(zeo_frame); zeo_wit_current_set = NULL;\n  if (!ready) return {state}_wait(entry);",
        implementation.symbol
    );
    source.push_str(&returned);
    let _ = writeln!(
        source,
        "  {state}_drop(entry); return APP_CALLBACK_CODE_EXIT;\n}}"
    );
    let _ = writeln!(
        source,
        "app_callback_code_t {}_callback(app_event_t *event) {{\n  {state} *entry = {state}_current; if (!entry) abort();\n  if (event->event >= APP_EVENT_SUBTASK && event->event <= APP_EVENT_FUTURE_WRITE) {{\n    if (event->event == APP_EVENT_SUBTASK && entry->timer == event->waitable) {{ app_subtask_drop(entry->timer); entry->timer = 0; }}\n    else if (!zeo_wit_native_complete(event->waitable, &entry->set, event->event, event->code)) {{ if (event->event != APP_EVENT_SUBTASK) abort(); zeo_wit_async_call *call = zeo_wit_async_calls; while (call && call->handle != event->waitable) call = call->next; if (!call || call->set != &entry->set) abort(); if (event->code == WASIP3_SUBTASK_STARTED) call->starting = false; else {{ call->terminal = event->code; call->ready = true; app_subtask_drop(call->handle); call->handle = 0; }} }}\n  }}\n  else if (event->event == APP_EVENT_CANCEL) {{ entry->cancelled = true; zeo_wit_cancel_native_waits(&entry->set); zeo_wit_cancel_imports(&entry->set); if (entry->timer || zeo_wit_pending(&entry->set)) return APP_CALLBACK_CODE_WAIT(entry->set); }}\n  else if (event->event == APP_EVENT_NONE) {{ if (entry->timer) abort(); }}\n  else abort();\n  {frame} *zeo_frame = &entry->frame;\n  zeo_wit_current_set = &entry->set; bool ready = {}_poll(zeo_frame); zeo_wit_current_set = NULL;\n  if (!ready) return {state}_wait(entry);\n  if (entry->cancelled) {{ {state}_drop(entry); app_task_cancel(); return APP_CALLBACK_CODE_EXIT; }}",
        function.binder_name, implementation.symbol
    );
    source.push_str(&returned);
    let _ = writeln!(
        source,
        "  {state}_drop(entry); return APP_CALLBACK_CODE_EXIT;\n}}"
    );
    source
        .replace("app_", &format!("{world_c}_"))
        .replace("APP_", &format!("{}_", world_c.to_ascii_uppercase()))
}

pub(super) fn async_scalar_import_bridge(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
    world_c: &str,
) -> String {
    let parameters = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            format!(
                "{} p{index}",
                if resource_type(bindings, ty).is_some() {
                    "int32_t"
                } else {
                    c_type(&ty.name)
                }
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let native_parameters = function
        .parameters
        .iter()
        .enumerate()
        .filter_map(|(index, ty)| {
            resource_type(bindings, ty)
                .map(|(resource, _)| format!("{} c{index} = {{p{index}}}; ", resource.import_c))
        })
        .collect::<String>();
    let owned_parameters = function
        .parameters
        .iter()
        .enumerate()
        .filter_map(|(index, ty)| {
            resource_type(bindings, ty).map(|(resource, _)| (index, resource))
        })
        .collect::<Vec<_>>();
    let captured = if owned_parameters.is_empty() {
        String::new()
    } else {
        let mut out = format!(
            "call->owned = calloc({}, sizeof(*call->owned)); if (!call->owned) abort(); ",
            owned_parameters.len()
        );
        for (slot, (index, _)) in owned_parameters.iter().enumerate() {
            let _ = write!(out, "call->owned[{slot}] = p{index}; ");
        }
        out
    };
    let cleanup = if owned_parameters.is_empty() {
        String::new()
    } else {
        let mut out = String::from(
            "if (call->starting && call->terminal == WASIP3_SUBTASK_RETURNED_CANCELLED) { ",
        );
        for (slot, (_, resource)) in owned_parameters.iter().enumerate() {
            let _ = write!(
                out,
                "{}(({}){{call->owned[{slot}]}}); ",
                resource.drop_c, resource.import_c
            );
        }
        out.push_str("} free(call->owned); ");
        out
    };
    let arguments = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if resource_type(bindings, ty).is_some() {
                format!("c{index}")
            } else {
                format!("p{index}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let native_arguments = if matches!(function.result.shape, Shape::Void) {
        arguments
    } else if arguments.is_empty() {
        "(void *)&call->result".into()
    } else {
        format!("{arguments}, (void *)&call->result")
    };
    let owned_result = resource_type(bindings, &function.result).is_some();
    let result = if owned_result {
        "zeo_wit_async_resource_outcome"
    } else {
        types
            .get(&function.result.name)
            .map(String::as_str)
            .unwrap_or_else(|| c_type(&function.result.name))
    };
    let mut source = format!(
        "void *{}({parameters}) {{ zeo_wit_async_call *call = calloc(1, sizeof(*call)); if (!call) abort(); {captured}{native_parameters}wasip3_subtask_status_t status = {}({native_arguments}); switch (WASIP3_SUBTASK_STATE(status)) {{ case WASIP3_SUBTASK_RETURNED: call->ready = true; call->terminal = WASIP3_SUBTASK_RETURNED; break; case WASIP3_SUBTASK_STARTING: call->starting = true; __attribute__((fallthrough)); case WASIP3_SUBTASK_STARTED: if (!zeo_wit_current_set) abort(); call->handle = WASIP3_SUBTASK_HANDLE(status); call->set = zeo_wit_current_set; app_waitable_join(call->handle, *call->set); call->next = zeo_wit_async_calls; zeo_wit_async_calls = call; break; default: abort(); }} return call; }}\nbool {}_ready(void *raw) {{ zeo_wit_async_call *call = raw; if (!call) abort(); return call->ready; }}\n{result} {}_release(void *raw) {{ zeo_wit_async_call *call = raw; if (!call || !call->ready || (call->terminal != WASIP3_SUBTASK_RETURNED && call->terminal != WASIP3_SUBTASK_RETURNED_CANCELLED)) abort(); zeo_wit_async_call **slot = &zeo_wit_async_calls; while (*slot && *slot != call) slot = &(*slot)->next; if (*slot) *slot = call->next; {cleanup}",
        function.c_name, function.binder_name, function.c_name, function.c_name
    );
    if let Some((resource, _)) = resource_type(bindings, &function.result) {
        let _ = writeln!(
            source,
            "{result} outcome = {{0}}; outcome.status = call->terminal == WASIP3_SUBTASK_RETURNED ? 0 : 1; if (!outcome.status) {{ {} value; memcpy(&value, &call->result, sizeof(value)); outcome.handle = value.__handle; }} free(call); return outcome; }}",
            resource.import_c
        );
    } else if function.result.shape.result().is_some() {
        let raw = result_c_type(bindings, function, &function.result, false);
        let _ = writeln!(
            source,
            "_Static_assert(sizeof({raw}) <= sizeof(call->result), \"async WIT result storage\"); {raw} value; memcpy(&value, &call->result, sizeof(value)); {result} output = {{0}}; output.tag = value.is_err ? 1 : 0; if (value.is_err) output.payload.v1.f0 = value.val.err; else output.payload.v0.f0 = value.val.ok; free(call); return output; }}"
        );
    } else if matches!(function.result.shape, Shape::Void) {
        source.push_str("free(call); return; }\n");
    } else {
        let _ = writeln!(
            source,
            "{result} value; memcpy(&value, &call->result, sizeof(value)); free(call); return value; }}"
        );
    }
    source.replace("app_", &format!("{world_c}_"))
}

pub(super) fn runtime_support(bindings: &Prepared, world_c: &str) -> String {
    let mut source = String::new();
    // wasi-sdk and wit-bindgen share the Component Model callback event codes.
    source.push_str("typedef struct zeo_wit_native_wait { struct zeo_wit_native_wait *next; uint32_t handle; uint32_t event; uint32_t *set; void (*complete)(void *, uint32_t); void (*cancel)(void *); void *context; bool pending; bool cancel_requested; } zeo_wit_native_wait;\nstatic zeo_wit_native_wait *zeo_wit_native_waits;\nstatic uint32_t *zeo_wit_current_set;\nbool zeo_wit_register_waitable(uint32_t handle, uint32_t event, void (*complete)(void *, uint32_t), void (*cancel)(void *), void *context) { if (!zeo_wit_current_set) return false; if (event < WASIP3_EVENT_SUBTASK || event > WASIP3_EVENT_FUTURE_WRITE) abort(); zeo_wit_native_wait *wait = calloc(1, sizeof(*wait)); if (!wait) abort(); wait->handle = handle; wait->event = event; wait->set = zeo_wit_current_set; wait->complete = complete; wait->cancel = cancel; wait->context = context; wait->pending = true; wait->next = zeo_wit_native_waits; zeo_wit_native_waits = wait; wasip3_waitable_join(handle, *wait->set); return true; }\nbool zeo_wit_register_subtask(uint32_t handle, void (*complete)(void *, uint32_t), void *context) { return zeo_wit_register_waitable(handle, WASIP3_EVENT_SUBTASK, complete, NULL, context); }\nvoid zeo_wit_unregister_waitable(uint32_t handle) { zeo_wit_native_wait **slot = &zeo_wit_native_waits; while (*slot && (*slot)->handle != handle) slot = &(*slot)->next; if (!*slot) abort(); zeo_wit_native_wait *wait = *slot; *slot = wait->next; free(wait); }\nvoid zeo_wit_unregister_subtask(uint32_t handle) { zeo_wit_unregister_waitable(handle); }\nstatic bool zeo_wit_native_pending(uint32_t *set) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->set == set && wait->pending) return true; return false; }\nstatic void zeo_wit_cancel_native_waits(uint32_t *set) { zeo_wit_native_wait *wait = zeo_wit_native_waits; while (wait) { zeo_wit_native_wait *next = wait->next; if (wait->set == set && wait->pending && wait->cancel && !wait->cancel_requested) { wait->cancel_requested = true; wait->cancel(wait->context); } wait = next; } }\nstatic bool zeo_wit_native_complete(uint32_t handle, uint32_t *set, uint32_t event, uint32_t code) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->handle == handle && wait->set == set && wait->pending) { if (wait->event != event) abort(); wait->pending = false; wait->complete(wait->context, code); return true; } return false; }\n");
    source.push_str("void zeo_wit_detach_waitable(uint32_t handle) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->handle == handle && wait->pending) { wasip3_waitable_join(handle, 0); return; } abort(); }\nvoid zeo_wit_rejoin_waitable(uint32_t handle) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->handle == handle && wait->pending) { wasip3_waitable_join(handle, *wait->set); return; } abort(); }\nvoid zeo_wit_detach_subtask(uint32_t handle) { zeo_wit_detach_waitable(handle); }\nvoid zeo_wit_rejoin_subtask(uint32_t handle) { zeo_wit_rejoin_waitable(handle); }\n");
    if bindings
        .imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureU32))
    {
        source.push_str(
            &r#"typedef struct { uint32_t status; uint32_t value; } zeo_wit_future_outcome;
typedef struct { uint32_t handle; uint32_t value; uint32_t code; bool ready; bool registered; } zeo_wit_future_read;
static void zeo_wit_future_complete(void *raw, uint32_t code) { zeo_wit_future_read *read = raw; read->code = code; read->ready = true; }
static void zeo_wit_future_cancel(void *raw) {
  zeo_wit_future_read *read = raw;
  zeo_wit_detach_waitable(read->handle);
  uint32_t code = hello_future_u32_cancel_read(read->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(read->handle); return; }
  read->code = code;
  read->ready = true;
  zeo_wit_unregister_waitable(read->handle);
  read->registered = false;
}
void *zeo_wit_future_u32_start(uint32_t handle) {
  zeo_wit_future_read *read = calloc(1, sizeof(*read));
  if (!read) abort();
  read->handle = handle;
  read->code = hello_future_u32_read(handle, &read->value);
  if (read->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    read->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_FUTURE_READ, zeo_wit_future_complete, zeo_wit_future_cancel, read);
    if (!read->registered) abort();
  } else read->ready = true;
  return read;
}
bool zeo_wit_future_u32_ready(void *raw) { return ((zeo_wit_future_read *)raw)->ready; }
zeo_wit_future_outcome zeo_wit_future_u32_release(void *raw) {
  zeo_wit_future_read *read = raw;
  if (!read || !read->ready) abort();
  if (read->registered) { wasip3_waitable_join(read->handle, 0); zeo_wit_unregister_waitable(read->handle); }
  zeo_wit_future_outcome result = { HELLO_WAITABLE_STATE(read->code), read->value };
  hello_future_u32_drop_readable(read->handle);
  free(read);
  return result;
}
void zeo_wit_future_u32_drop(uint32_t handle) { hello_future_u32_drop_readable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings
        .imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureResultU32))
    {
        source.push_str(
            &r#"typedef struct { uint32_t status; bool is_err; uint32_t value; } zeo_wit_future_result_outcome;
typedef struct { uint32_t handle; hello_result_u32_u32_t value; uint32_t code; bool ready; bool registered; } zeo_wit_future_result_read;
static void zeo_wit_future_result_complete(void *raw, uint32_t code) { zeo_wit_future_result_read *read = raw; read->code = code; read->ready = true; }
static void zeo_wit_future_result_cancel(void *raw) {
  zeo_wit_future_result_read *read = raw;
  zeo_wit_detach_waitable(read->handle);
  uint32_t code = hello_future_result_u32_u32_cancel_read(read->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(read->handle); return; }
  read->code = code;
  read->ready = true;
  zeo_wit_unregister_waitable(read->handle);
  read->registered = false;
}
void *zeo_wit_future_result_u32_start(uint32_t handle) {
  zeo_wit_future_result_read *read = calloc(1, sizeof(*read));
  if (!read) abort();
  read->handle = handle;
  read->code = hello_future_result_u32_u32_read(handle, &read->value);
  if (read->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    read->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_FUTURE_READ, zeo_wit_future_result_complete, zeo_wit_future_result_cancel, read);
    if (!read->registered) abort();
  } else read->ready = true;
  return read;
}
bool zeo_wit_future_result_u32_ready(void *raw) { return ((zeo_wit_future_result_read *)raw)->ready; }
zeo_wit_future_result_outcome zeo_wit_future_result_u32_release(void *raw) {
  zeo_wit_future_result_read *read = raw;
  if (!read || !read->ready) abort();
  if (read->registered) { wasip3_waitable_join(read->handle, 0); zeo_wit_unregister_waitable(read->handle); }
  uint32_t state = HELLO_WAITABLE_STATE(read->code);
  zeo_wit_future_result_outcome result = { state, false, 0 };
  if (state == HELLO_WAITABLE_COMPLETED) {
    result.is_err = read->value.is_err;
    result.value = result.is_err ? read->value.val.err : read->value.val.ok;
  }
  hello_future_result_u32_u32_drop_readable(read->handle);
  free(read);
  return result;
}
void zeo_wit_future_result_u32_drop(uint32_t handle) { hello_future_result_u32_u32_drop_readable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings.imports.iter().any(|function| {
        matches!(function.result.shape, Shape::ByteStream)
            || function
                .parameters
                .iter()
                .any(|ty| matches!(ty.shape, Shape::ByteStream))
    }) {
        source.push_str(
            &r#"typedef struct { uint32_t status; uintptr_t count; } zeo_wit_stream_outcome;
typedef struct { uint32_t handle; uintptr_t capacity; uint32_t code; bool ready; bool registered; } zeo_wit_stream_read;
static void zeo_wit_stream_complete(void *raw, uint32_t code) { zeo_wit_stream_read *read = raw; read->code = code; read->ready = true; }
static void zeo_wit_stream_cancel(void *raw) {
  zeo_wit_stream_read *read = raw;
  zeo_wit_detach_waitable(read->handle);
  uint32_t code = hello_stream_u8_cancel_read(read->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(read->handle); return; }
  read->code = code;
  read->ready = true;
  zeo_wit_unregister_waitable(read->handle);
  read->registered = false;
}
void *zeo_wit_stream_u8_start(uint32_t handle, uint8_t *output, uintptr_t capacity) {
  zeo_wit_stream_read *read = calloc(1, sizeof(*read));
  if (!read) abort();
  read->handle = handle;
  read->capacity = capacity;
  read->code = hello_stream_u8_read(handle, output, capacity);
  if (read->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    read->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_STREAM_READ, zeo_wit_stream_complete, zeo_wit_stream_cancel, read);
    if (!read->registered) abort();
  } else read->ready = true;
  return read;
}
bool zeo_wit_stream_u8_ready(void *raw) { return ((zeo_wit_stream_read *)raw)->ready; }
zeo_wit_stream_outcome zeo_wit_stream_u8_release(void *raw) {
  zeo_wit_stream_read *read = raw;
  if (!read || !read->ready) abort();
  if (read->registered) { wasip3_waitable_join(read->handle, 0); zeo_wit_unregister_waitable(read->handle); }
  zeo_wit_stream_outcome result = { HELLO_WAITABLE_STATE(read->code), HELLO_WAITABLE_COUNT(read->code) };
  if (result.count > read->capacity) abort();
  free(read);
  return result;
}
void zeo_wit_stream_u8_drop(uint32_t handle) { hello_stream_u8_drop_readable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings.imports.iter().any(|function| {
        function
            .parameters
            .iter()
            .any(|ty| matches!(ty.shape, Shape::ByteStream))
    }) {
        source.push_str(
            &r#"typedef struct { uint32_t reader; uint32_t writer; } zeo_wit_stream_handles;
typedef struct { uint32_t handle; uintptr_t capacity; uint32_t code; bool ready; bool registered; } zeo_wit_stream_write;
static void zeo_wit_stream_write_complete(void *raw, uint32_t code) { zeo_wit_stream_write *write = raw; write->code = code; write->ready = true; }
static void zeo_wit_stream_write_cancel(void *raw) {
  zeo_wit_stream_write *write = raw;
  zeo_wit_detach_waitable(write->handle);
  uint32_t code = hello_stream_u8_cancel_write(write->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(write->handle); return; }
  write->code = code;
  write->ready = true;
  zeo_wit_unregister_waitable(write->handle);
  write->registered = false;
}
zeo_wit_stream_handles zeo_wit_stream_u8_new(void) {
  hello_stream_u8_writer_t writer;
  hello_stream_u8_t reader = hello_stream_u8_new(&writer);
  return (zeo_wit_stream_handles){ reader, writer };
}
void *zeo_wit_stream_u8_write_start(uint32_t handle, zeo_slice input) {
  zeo_wit_stream_write *write = calloc(1, sizeof(*write));
  if (!write) abort();
  write->handle = handle;
  write->capacity = input.length;
  write->code = hello_stream_u8_write(handle, input.data, input.length);
  if (write->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    write->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_STREAM_WRITE, zeo_wit_stream_write_complete, zeo_wit_stream_write_cancel, write);
    if (!write->registered) abort();
  } else write->ready = true;
  return write;
}
bool zeo_wit_stream_u8_write_ready(void *raw) { return ((zeo_wit_stream_write *)raw)->ready; }
zeo_wit_stream_outcome zeo_wit_stream_u8_write_release(void *raw) {
  zeo_wit_stream_write *write = raw;
  if (!write || !write->ready) abort();
  if (write->registered) { wasip3_waitable_join(write->handle, 0); zeo_wit_unregister_waitable(write->handle); }
  zeo_wit_stream_outcome result = { HELLO_WAITABLE_STATE(write->code), HELLO_WAITABLE_COUNT(write->code) };
  if (result.count > write->capacity) abort();
  free(write);
  return result;
}
void zeo_wit_stream_u8_drop_writer(uint32_t handle) { hello_stream_u8_drop_writable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings
        .exports
        .iter()
        .any(|function| function.asynchronous)
        || bindings
            .imports
            .iter()
            .any(|function| function.asynchronous)
    {
        source.push_str("typedef struct zeo_wit_async_call { struct zeo_wit_async_call *next; uint64_t result; uint32_t handle; uint32_t *set; uint32_t terminal; uint32_t *owned; bool ready; bool cancelling; bool starting; } zeo_wit_async_call;\nstatic zeo_wit_async_call *zeo_wit_async_calls;\nstatic bool zeo_wit_pending(uint32_t *set) { if (zeo_wit_native_pending(set)) return true; for (zeo_wit_async_call *call = zeo_wit_async_calls; call; call = call->next) if (call->set == set && !call->ready) return true; return false; }\nstatic void zeo_wit_cancel_imports(uint32_t *set) { for (zeo_wit_async_call *call = zeo_wit_async_calls; call; call = call->next) { if (call->set != set || call->ready || call->cancelling) continue; call->cancelling = true; wasip3_waitable_join(call->handle, 0); wasip3_subtask_status_t status = wasip3_subtask_cancel(call->handle); switch (WASIP3_SUBTASK_STATE(status)) { case WASIP3_SUBTASK_RETURNED: case WASIP3_SUBTASK_RETURNED_CANCELLED: call->terminal = WASIP3_SUBTASK_STATE(status); call->ready = true; wasip3_subtask_drop(call->handle); call->handle = 0; break; case WASIP3_SUBTASK_STARTED_CANCELLED: if (call->starting) { call->terminal = WASIP3_SUBTASK_RETURNED_CANCELLED; call->ready = true; wasip3_subtask_drop(call->handle); call->handle = 0; } else wasip3_waitable_join(call->handle, *set); break; default: abort(); } } }\n");
    }
    source
}
