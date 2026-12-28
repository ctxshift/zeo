#if defined(__APPLE__)
#ifndef _DARWIN_C_SOURCE
#define _DARWIN_C_SOURCE
#endif
#elif !defined(_WIN32)
#define _POSIX_C_SOURCE 200809L
#endif

#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
#include <psapi.h>
#include <wchar.h>
#else
#include <dirent.h>
#include <errno.h>
#include <signal.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <time.h>
#endif

// Driver scopes run on the main thread. Each transition charges the preceding
// interval to its innermost scope, including any synchronous native tool wait.
static const char *const names[] = {
    "other", "load", "parse", "check", "specialize", "lower", "emit_c",
    "cache_lookup", "cache_validate", "preprocess", "compile_c", "link",
    "publish", "toolchain", "cache_publish", "cleanup", "instrumentation",
    "check_compiler_identity", "definition_cache_load", "definition_cache_validate", "check_definition",
    "resolve_packages", "resolve_payload", "resolve_discovery", "resolve_source_io",
    "resolve_parse", "resolve_collect", "resolve_imports", "resolve_bind",
    "resolve_test_scan", "resolve_test_scan_hit",
};
enum { phase_count = sizeof(names) / sizeof(*names), stack_capacity = 256, slow_capacity = 10 };
enum { path_capacity = 4096 };
enum { compile_slots = 32 };

typedef struct {
    uint64_t wall, cpu, child_cpu, calls, child_samples, child_missing;
} Phase;

typedef struct {
    unsigned phase;
    uint64_t wall_start, cpu_start, child_start, unit_id;
    char label[192];
} Scope;

typedef struct {
    uint64_t wall, cpu, child_cpu, start, unit_id;
    unsigned cancelled;
    char label[192];
} SlowUnit;

static struct {
    int enabled, progress, resources, invalid;
    unsigned depth;
    uint64_t started, wall, cpu, progress_at, generated_files, generated_bytes;
    uint64_t unit_count, scratch_peak, scratch_samples, scratch_failed, scratch_at;
    uint64_t retained, image, counters[9];
    uint64_t compile_in_flight, compile_peak;
    uint64_t running_peak, worker_resident_peak, all_workers_resident_peak, cancelled, worker_samples;
    int worker_resident_known, all_workers_resident_known;
    int retained_known, image_known;
    char stage[path_capacity];
    Phase phases[phase_count];
    Scope stack[stack_capacity];
    SlowUnit compiling[compile_slots];
    SlowUnit slow[slow_capacity];
} trace;

typedef struct {
#ifndef _WIN32
    struct sigaction prior;
#endif
    int restore;
} TracePipe;

static TracePipe trace_pipe_begin(void) {
    TracePipe pipe = {0};
#ifndef _WIN32
    struct sigaction ignore = {0};
    ignore.sa_handler = SIG_IGN;
    sigemptyset(&ignore.sa_mask);
    // No child is spawned while a trace record is written on the driver thread.
    pipe.restore = sigaction(SIGPIPE, &ignore, &pipe.prior) == 0;
#endif
    return pipe;
}

static void trace_pipe_end(TracePipe pipe) {
#ifndef _WIN32
    if (pipe.restore) {
#ifdef __APPLE__
        // Darwin can keep trace bytes buffered after EPIPE. libc++ flushes
        // stderr again at exit, so discard those undeliverable bytes here.
        if (fflush(stderr) == EOF && errno == EPIPE) (void)fpurge(stderr);
#endif
        sigaction(SIGPIPE, &pipe.prior, NULL);
    }
#else
    (void)pipe;
#endif
}

#ifdef _WIN32
static uint64_t cpu_for(HANDLE handle) {
    FILETIME create, exit, kernel, user;
    if (!GetProcessTimes(handle, &create, &exit, &kernel, &user)) return UINT64_MAX;
    uint64_t k = ((uint64_t)kernel.dwHighDateTime << 32) | kernel.dwLowDateTime;
    uint64_t u = ((uint64_t)user.dwHighDateTime << 32) | user.dwLowDateTime;
    return (k + u) * 100;
}
static uint64_t wall_now(void) {
    LARGE_INTEGER tick, frequency;
    QueryPerformanceCounter(&tick);
    QueryPerformanceFrequency(&frequency);
    return (uint64_t)(tick.QuadPart / frequency.QuadPart) * 1000000000
        + (uint64_t)(tick.QuadPart % frequency.QuadPart) * 1000000000 / frequency.QuadPart;
}
static uint64_t compiler_cpu(void) { return cpu_for(GetCurrentProcess()); }
static uint64_t peak_memory(void) {
    PROCESS_MEMORY_COUNTERS memory;
    if (!K32GetProcessMemoryInfo(GetCurrentProcess(), &memory, sizeof(memory))) return UINT64_MAX;
    return memory.PeakWorkingSetSize;
}
#else
static uint64_t timeval_ns(struct timeval t) {
    return (uint64_t)t.tv_sec * 1000000000 + (uint64_t)t.tv_usec * 1000;
}
static uint64_t usage_cpu(int who) {
    struct rusage usage;
    if (getrusage(who, &usage) != 0) return UINT64_MAX;
    return timeval_ns(usage.ru_utime) + timeval_ns(usage.ru_stime);
}
static uint64_t wall_now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000 + (uint64_t)t.tv_nsec;
}
static uint64_t compiler_cpu(void) { return usage_cpu(RUSAGE_SELF); }
static uint64_t peak_memory(void) {
    struct rusage usage;
    if (getrusage(RUSAGE_SELF, &usage) != 0) return UINT64_MAX;
#ifdef __APPLE__
    return (uint64_t)usage.ru_maxrss;
#else
    return (uint64_t)usage.ru_maxrss * 1024;
#endif
}
#endif

static int flag(const char *name) {
    const char *value = getenv(name);
    return value && strcmp(value, "1") == 0;
}

static unsigned current_phase(void) {
    return trace.depth ? trace.stack[trace.depth - 1].phase : 0;
}

static uint64_t transition(void) {
    uint64_t wall = wall_now(), cpu = compiler_cpu();
    Phase *phase = &trace.phases[current_phase()];
    phase->wall += wall - trace.wall;
    if (cpu != UINT64_MAX && trace.cpu != UINT64_MAX) phase->cpu += cpu - trace.cpu;
    else trace.invalid = 1;
    trace.wall = wall;
    trace.cpu = cpu;
    return wall;
}

uint32_t zdev_trace_start(void) {
    if (!flag("ZEO_BUILD_TRACE")) return 0;
    memset(&trace, 0, sizeof(trace));
    trace.enabled = 1;
    trace.progress = flag("ZEO_BUILD_TRACE_PROGRESS");
    trace.resources = flag("ZEO_BUILD_TRACE_RESOURCES");
    trace.started = trace.wall = wall_now();
    trace.cpu = compiler_cpu();
    if (trace.progress) {
        TracePipe pipe = trace_pipe_begin();
        fprintf(stderr, "zeo build trace: started\n");
        trace_pipe_end(pipe);
    }
    return 1;
}

uintptr_t zdev_trace_enter(uint8_t *name, uintptr_t length, uint8_t *unit, uintptr_t label_length) {
    const char *label = (const char *)unit;
    if (!trace.enabled) return 0;
    unsigned phase = 1;
    while (phase < phase_count && (strlen(names[phase]) != length || memcmp(names[phase], name, length))) ++phase;
    if (phase == phase_count || trace.depth == stack_capacity) {
        trace.invalid = 1;
        return 0;
    }
    uint64_t started = transition();
    Scope *scope = &trace.stack[trace.depth++];
    scope->phase = phase;
    scope->wall_start = started;
    scope->cpu_start = trace.cpu;
    scope->child_start = trace.phases[phase].child_cpu;
    scope->label[0] = 0;
    if (label_length) {
        scope->unit_id = ++trace.unit_count;
        if (label_length >= sizeof(scope->label)) {
            label_length = sizeof(scope->label) - 1;
            while (((unsigned char)label[label_length] & 0xc0) == 0x80) --label_length;
        }
        for (size_t i = 0; i < label_length; ++i) scope->label[i] = label[i] == '\\' ? '/' : label[i];
        scope->label[label_length] = 0;
    }
    ++trace.phases[phase].calls;
    if (trace.progress && started - trace.progress_at >= 1000000000) {
        TracePipe pipe = trace_pipe_begin();
        fprintf(stderr, "zeo build trace: %s at %.3fs\n", names[phase], (double)(started - trace.started) / 1e9);
        trace_pipe_end(pipe);
        trace.progress_at = started;
    }
    return trace.depth;
}

static void record_slow(SlowUnit unit) {
    if (!unit.label[0]) return;
    for (unsigned i = 0; i < slow_capacity; ++i) {
        if (unit.wall <= trace.slow[i].wall) continue;
        memmove(trace.slow + i + 1, trace.slow + i, (slow_capacity - i - 1) * sizeof(SlowUnit));
        trace.slow[i] = unit;
        break;
    }
}

void zdev_trace_leave(uintptr_t token) {
    if (!token) return;
    if (token != trace.depth) { trace.invalid = 1; return; }
    Scope *scope = &trace.stack[trace.depth - 1];
    uint64_t elapsed = transition() - scope->wall_start;
    --trace.depth;
    if (!scope->label[0]) return;
    SlowUnit unit = {.wall = elapsed, .unit_id = scope->unit_id,
        .cpu = trace.cpu == UINT64_MAX || scope->cpu_start == UINT64_MAX ? 0 : trace.cpu - scope->cpu_start,
        .child_cpu = trace.phases[scope->phase].child_cpu - scope->child_start,
        .start = scope->wall_start - trace.started};
    memcpy(unit.label, scope->label, sizeof(unit.label));
    record_slow(unit);
}

uint64_t zdev_trace_child_begin(int32_t pid) {
#ifdef _WIN32
    return (uintptr_t)OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, (DWORD)pid);
#else
    (void)pid;
    return usage_cpu(RUSAGE_CHILDREN);
#endif
}

static void record_child_cpu(uint64_t cpu) {
    Phase *phase = &trace.phases[current_phase()];
    if (cpu == UINT64_MAX) ++phase->child_missing;
    else { phase->child_cpu += cpu; ++phase->child_samples; }
}

void zdev_trace_child_usage(uint64_t cpu) {
    if (trace.enabled) record_child_cpu(cpu);
}

void zdev_trace_child_end(uint64_t token) {
    uint64_t cpu = UINT64_MAX;
#ifdef _WIN32
    HANDLE handle = (HANDLE)(uintptr_t)token;
    if (handle) { cpu = cpu_for(handle); CloseHandle(handle); }
#else
    uint64_t now = usage_cpu(RUSAGE_CHILDREN);
    if (now != UINT64_MAX && token != UINT64_MAX) cpu = now - token;
#endif
    record_child_cpu(cpu);
}

void zdev_trace_generated(uint64_t bytes) {
    if (!trace.enabled) return;
    ++trace.generated_files;
    trace.generated_bytes += bytes;
}

void zdev_trace_counter(uint32_t counter, uint64_t value) {
    if (trace.enabled && counter < sizeof(trace.counters) / sizeof(*trace.counters)) trace.counters[counter] += value;
}

extern void zdev_sample_compile_workers(uint64_t *running, uint64_t *resident);

static void sample_compile_workers(void) {
    if (!trace.resources) return;
    const uintptr_t scope = zdev_trace_enter((uint8_t *)"instrumentation", sizeof("instrumentation") - 1, NULL, 0);
    uint64_t running, resident;
    zdev_sample_compile_workers(&running, &resident);
    ++trace.worker_samples;
    if (running > trace.running_peak) trace.running_peak = running;
    if (running && resident != UINT64_MAX) {
        trace.all_workers_resident_known = 1;
        if (resident > trace.all_workers_resident_peak) trace.all_workers_resident_peak = resident;
    }
    zdev_trace_leave(scope);
}

uint32_t zdev_trace_worker_sampling(void) {
    return trace.resources != 0;
}

void zdev_trace_sample_workers(void) {
    sample_compile_workers();
}

uint32_t zdev_trace_async_compile_begin(uint8_t *label, uintptr_t length) {
    const uint64_t started = wall_now() - trace.started;
    if (++trace.compile_in_flight > trace.compile_peak) trace.compile_peak = trace.compile_in_flight;
    sample_compile_workers();
    for (unsigned i = 0; i < compile_slots; ++i) {
        SlowUnit *unit = &trace.compiling[i];
        if (unit->unit_id) continue;
        unit->unit_id = ++trace.unit_count;
        unit->start = started;
        if (length >= sizeof(unit->label)) {
            length = sizeof(unit->label) - 1;
            while ((label[length] & 0xc0) == 0x80) --length;
        }
        for (size_t j = 0; j < length; ++j) unit->label[j] = label[j] == '\\' ? '/' : (char)label[j];
        unit->label[length] = 0;
        return i + 1;
    }
    trace.invalid = 1;
    return 0;
}

void zdev_trace_async_compile_end(uint32_t token, uint64_t cpu, uint64_t resident, uint32_t cancelled) {
    const uint64_t finished = wall_now() - trace.started;
    --trace.compile_in_flight;
    if (cancelled) ++trace.cancelled;
    if (trace.resources && resident != UINT64_MAX) {
        trace.worker_resident_known = 1;
        if (resident > trace.worker_resident_peak) trace.worker_resident_peak = resident;
    }
    if (token) {
        SlowUnit *unit = &trace.compiling[token - 1];
        unit->wall = finished - unit->start;
        unit->cpu = UINT64_MAX;
        unit->child_cpu = cpu;
        unit->cancelled = cancelled;
        record_slow(*unit);
        unit->unit_id = 0;
    }
    sample_compile_workers();
}

static int copy_path(char out[path_capacity], const char *in, size_t length) {
    if (length >= path_capacity) return 0;
    if (length) memcpy(out, in, length);
    out[length] = 0;
    return 1;
}

#ifdef _WIN32
static uint64_t walk(wchar_t *path, size_t length, int directory) {
    if (!directory) {
        WIN32_FILE_ATTRIBUTE_DATA data;
        if (!GetFileAttributesExW(path, GetFileExInfoStandard, &data) ||
            (data.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT))) return UINT64_MAX;
        return ((uint64_t)data.nFileSizeHigh << 32) | data.nFileSizeLow;
    }
    if (length >= path_capacity - 3) return UINT64_MAX;
    path[length++] = L'\\';
    path[length] = L'*';
    path[length + 1] = 0;
    WIN32_FIND_DATAW data;
    HANDLE find = FindFirstFileW(path, &data);
    if (find == INVALID_HANDLE_VALUE) return GetLastError() == ERROR_FILE_NOT_FOUND ? 0 : UINT64_MAX;
    uint64_t bytes = 0;
    do {
        if (data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) continue;
        if (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
            if (!wcscmp(data.cFileName, L".") || !wcscmp(data.cFileName, L"..")) continue;
            size_t count = wcslen(data.cFileName);
            if (length + count >= path_capacity) { bytes = UINT64_MAX; break; }
            memcpy(path + length, data.cFileName, (count + 1) * sizeof(wchar_t));
            uint64_t sub = walk(path, length + count, 1);
            if (sub == UINT64_MAX) { bytes = sub; break; }
            bytes += sub;
        } else {
            bytes += ((uint64_t)data.nFileSizeHigh << 32) | data.nFileSizeLow;
        }
    } while (FindNextFileW(find, &data));
    if (GetLastError() != ERROR_NO_MORE_FILES) bytes = UINT64_MAX;
    FindClose(find);
    return bytes;
}
static uint64_t storage(const char *path, int directory) {
    wchar_t wide[path_capacity], absolute[path_capacity];
    int count = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, wide, path_capacity);
    if (!count) return UINT64_MAX;
    for (int i = 0; i < count; ++i) if (wide[i] == L'/') wide[i] = L'\\';
    if (wcsncmp(wide, L"\\\\?\\", 4) == 0) return walk(wide, (size_t)count - 1, directory);
    DWORD length = GetFullPathNameW(wide, path_capacity, absolute, NULL);
    if (!length || length >= path_capacity - 8) return UINT64_MAX;
    if (absolute[0] == L'\\' && absolute[1] == L'\\') {
        wmemcpy(wide, L"\\\\?\\UNC\\", 8);
        wmemcpy(wide + 8, absolute + 2, (size_t)length - 1);
    } else {
        wmemcpy(wide, L"\\\\?\\", 4);
        wmemcpy(wide + 4, absolute, (size_t)length + 1);
    }
    return walk(wide, wcslen(wide), directory);
}
#else
static uint64_t walk(char *path, size_t length, int directory) {
    struct stat info;
    if (lstat(path, &info) != 0) return UINT64_MAX;
    if (S_ISREG(info.st_mode)) return directory ? UINT64_MAX : (uint64_t)info.st_size;
    if (!S_ISDIR(info.st_mode)) return 0;
    if (!directory) return UINT64_MAX;
    DIR *dir = opendir(path);
    if (!dir) return UINT64_MAX;
    path[length++] = '/';
    uint64_t bytes = 0;
    for (;;) {
        errno = 0;
        struct dirent *entry = readdir(dir);
        if (!entry) { if (errno) bytes = UINT64_MAX; break; }
        if (!strcmp(entry->d_name, ".") || !strcmp(entry->d_name, "..")) continue;
        size_t count = strlen(entry->d_name);
        if (length + count >= path_capacity) { bytes = UINT64_MAX; break; }
        memcpy(path + length, entry->d_name, count + 1);
        if (lstat(path, &info) != 0) { bytes = UINT64_MAX; break; }
        if (S_ISDIR(info.st_mode)) {
            uint64_t sub = walk(path, length + count, 1);
            if (sub == UINT64_MAX) { bytes = sub; break; }
            bytes += sub;
        } else if (S_ISREG(info.st_mode)) {
            bytes += (uint64_t)info.st_size;
        }
    }
    closedir(dir);
    return bytes;
}
static uint64_t storage(const char *path, int directory) {
    char copy[path_capacity];
    if (!copy_path(copy, path, strlen(path))) return UINT64_MAX;
    return walk(copy, strlen(copy), directory);
}
#endif

static uintptr_t instrumentation_scope(void) {
    static uint8_t name[] = "instrumentation";
    return zdev_trace_enter(name, sizeof(name) - 1, NULL, 0);
}

void zdev_trace_stage(uint8_t *path, uintptr_t length) {
    if (trace.resources && !copy_path(trace.stage, (const char *)path, length)) ++trace.scratch_failed;
}

void zdev_trace_scratch(uint32_t force) {
    if (!trace.resources || !trace.stage[0]) return;
    uint64_t now = wall_now();
    if (!force && now - trace.scratch_at < 250000000) return;
    trace.scratch_at = now;
    uintptr_t scope = instrumentation_scope();
    uint64_t bytes = storage(trace.stage, 1);
    if (bytes == UINT64_MAX) ++trace.scratch_failed;
    else {
        ++trace.scratch_samples;
        if (bytes > trace.scratch_peak) trace.scratch_peak = bytes;
    }
    zdev_trace_leave(scope);
}

void zdev_trace_storage(uint32_t directory, uint8_t *path, uintptr_t length) {
    if (!trace.resources) return;
    uintptr_t scope = instrumentation_scope();
    char copy[path_capacity];
    uint64_t bytes = !length ? 0 : UINT64_MAX;
    if (length && copy_path(copy, (const char *)path, length)) bytes = storage(copy, directory != 0);
    if (directory) { trace.retained = bytes; trace.retained_known = bytes != UINT64_MAX; }
    else { trace.image = bytes; trace.image_known = bytes != UINT64_MAX; }
    zdev_trace_leave(scope);
}

static void json_string(const char *text) {
    fputc('"', stderr);
    for (; *text; ++text) {
        unsigned char c = (unsigned char)*text;
        if (c == '"' || c == '\\') fprintf(stderr, "\\%c", c);
        else if (c < 32) fprintf(stderr, "\\u%04x", (unsigned)c);
        else fputc(c, stderr);
    }
    fputc('"', stderr);
}

static void json_value(const char *name, uint64_t value, int available) {
    fprintf(stderr, ",\"%s\":", name);
    if (available) fprintf(stderr, "%" PRIu64, value);
    else fputs("null", stderr);
}

void zdev_trace_finish(uint32_t success) {
    if (!trace.enabled) return;
    TracePipe pipe = trace_pipe_begin();
    uint64_t elapsed = transition() - trace.started;
    uint64_t memory = peak_memory();
    fprintf(stderr, "{\"kind\":\"zeo.build.trace.v1\",\"success\":%s,\"complete\":%s,\"critical_path_wall_ns\":%" PRIu64,
            success ? "true" : "false", trace.invalid || trace.depth || trace.compile_in_flight ? "false" : "true", elapsed);
    json_value("peak_compiler_resident_bytes", memory, memory != UINT64_MAX);
    json_value("sampled_peak_scratch_bytes", trace.scratch_peak, trace.scratch_samples != 0);
    json_value("scratch_samples", trace.scratch_samples, trace.resources);
    json_value("scratch_failed_samples", trace.scratch_failed, trace.resources);
    json_value("retained_cache_bytes", trace.retained, trace.retained_known);
    json_value("executable_bytes", trace.image, trace.image_known);
    json_value("generated_files", trace.generated_files, 1);
    json_value("generated_bytes", trace.generated_bytes, 1);
    json_value("peak_native_compiles_in_flight", trace.compile_peak, 1);
    json_value("sampled_peak_native_compiles_running", trace.running_peak, trace.resources);
    json_value("sampled_peak_native_workers_resident_bytes", trace.all_workers_resident_peak, trace.all_workers_resident_known);
    json_value("peak_native_worker_resident_bytes", trace.worker_resident_peak, trace.worker_resident_known);
    json_value("native_worker_samples", trace.worker_samples, trace.resources);
    json_value("native_compiles_cancelled", trace.cancelled, 1);
    static const char *const counters[] = { "frontend_cache_hits", "frontend_cache_misses", "object_hits", "object_misses", "link_hits", "link_misses",
        "msvc_generated_preprocesses", "msvc_generated_transcript_bytes", "msvc_generated_proof_hits" };
    for (unsigned i = 0; i < sizeof(counters) / sizeof(*counters); ++i) json_value(counters[i], trace.counters[i], 1);
    fputs(",\"phases\":{", stderr);
    for (unsigned i = 0; i < phase_count; ++i) {
        Phase *phase = &trace.phases[i];
        fprintf(stderr, "%s\"%s\":{\"wall_ns\":%" PRIu64 ",\"compiler_cpu_ns\":%" PRIu64
                ",\"child_cpu_ns\":%" PRIu64 ",\"calls\":%" PRIu64 ",\"child_samples\":%" PRIu64 ",\"child_missing\":%" PRIu64 "}",
                i ? "," : "", names[i], phase->wall, phase->cpu, phase->child_cpu, phase->calls, phase->child_samples, phase->child_missing);
    }
    fputs("},\"slow_units\":[", stderr);
    for (unsigned i = 0; i < slow_capacity && trace.slow[i].wall; ++i) {
        SlowUnit *unit = &trace.slow[i];
        fputs(i ? ",{\"unit\":" : "{\"unit\":", stderr);
        json_string(unit->label);
        json_value("unit_id", unit->unit_id, 1);
        json_value("start_ns", unit->start, 1);
        json_value("wall_ns", unit->wall, 1);
        json_value("compiler_cpu_ns", unit->cpu, unit->cpu != UINT64_MAX);
        json_value("child_cpu_ns", unit->child_cpu, unit->child_cpu != UINT64_MAX);
        if (unit->cancelled) fputs(",\"cancelled\":true", stderr);
        fputc('}', stderr);
    }
    fputs("]}\n", stderr);
    trace_pipe_end(pipe);
    trace.enabled = trace.resources = 0;
}
