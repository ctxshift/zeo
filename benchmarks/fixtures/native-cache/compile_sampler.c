#ifndef _WIN32
#define _GNU_SOURCE
#endif
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#include <psapi.h>
static DWORD target;
static unsigned mode, denied;
static HANDLE sample_open(DWORD access, BOOL inherit, DWORD pid) {
    if (mode == 1 && pid == target) { ++denied; SetLastError(ERROR_ACCESS_DENIED); return NULL; }
    return OpenProcess(access, inherit, pid);
}
static BOOL WINAPI sample_memory(HANDLE process, PPROCESS_MEMORY_COUNTERS memory, DWORD size) {
    if (mode == 2 && GetProcessId(process) == target) { ++denied; SetLastError(ERROR_ACCESS_DENIED); return FALSE; }
    return K32GetProcessMemoryInfo(process, memory, size);
}
#define OpenProcess sample_open
#define K32GetProcessMemoryInfo sample_memory
#else
#include <errno.h>
#ifdef __linux__
#include <sys/prctl.h>
#endif
static char target[80];
static unsigned mode, denied;
static FILE *sample_open(const char *path, const char *flags) {
    if (mode && strcmp(path, target) == 0) {
        ++denied;
        if (mode == 1) { errno = EACCES; return NULL; }
        FILE *invalid = tmpfile();
        if (invalid) { fputs("invalid", invalid); rewind(invalid); }
        return invalid;
    }
    return fopen(path, flags);
}
#define fopen sample_open
#endif
#include "payload_path.c"

static uint8_t *start_worker(const char *exe, const char *name) {
    uint8_t packed[4096];
    int size = snprintf((char *)packed, sizeof(packed), "%s%c.%c%s.log%cchild", exe, 0, 0, name, 0);
    if (size < 0 || (size_t)size >= sizeof(packed)) return NULL;
    return zdev_compile_spawn(packed, (uintptr_t)size + 1, 4, NULL, 0, 0);
}

static void delay(void) {
#ifdef _WIN32
    Sleep(40);
#else
    struct timespec duration = {.tv_nsec = 40000000};
    nanosleep(&duration, NULL);
#endif
}

#ifdef __linux__
static uint8_t *start_with_argument(const char *exe, const char *argument) {
    uint8_t packed[4096];
    int size = snprintf((char *)packed, sizeof(packed), "%s%c.%c%s.log%c%s", exe, 0, 0, argument, 0, argument);
    if (size < 0 || (size_t)size >= sizeof(packed)) return NULL;
    return zdev_compile_spawn(packed, (uintptr_t)size + 1, 4, NULL, 0, 0);
}

static int touch(const char *name) {
    FILE *file = fopen(name, "w");
    return file && fclose(file) == 0;
}

static int wait_for_file(const char *name) {
    for (unsigned i = 0; i < 125; ++i) {
        if (access(name, F_OK) == 0) return 1;
        delay();
    }
    return 0;
}

static const uint64_t megabyte = UINT64_C(1024) * 1024;

static int memory_witness(const char *ready_file, const char *release_file) {
    size_t size = (size_t)(64 * megabyte);
    volatile uint8_t *memory = malloc(size);
    if (!memory || prctl(PR_SET_NAME, "worker\n(with)", 0, 0, 0) != 0) return 2;
    for (size_t i = 0; i < size; i += 1024) memory[i] = 1;
    int ready = touch(ready_file) && wait_for_file(release_file);
    free((void *)memory);
    return ready ? 0 : 3;
}

static int memory_child(void) {
    if (getenv("ZEO_FIXTURE_ORPHAN")) {
        const pid_t leader = getpid();
        const pid_t intermediate = fork();
        if (intermediate < 0) return 4;
        if (intermediate > 0) {
            int status;
            return waitpid(intermediate, &status, 0) != intermediate || !WIFEXITED(status) || WEXITSTATUS(status) != 0 ||
                !wait_for_file("memory-sampled");
        }
        const pid_t parent = getpid();
        const pid_t worker = fork();
        if (worker < 0) _exit(5);
        if (worker > 0) _exit(0);
        for (unsigned i = 0; i < 125 && getppid() == parent; ++i) delay();
        if (getppid() == parent || getppid() == leader || getpgrp() != leader) _exit(6);
    }
    return memory_witness("memory-ready", "memory-sampled");
}

static int sample_nested(const char *exe, int inner) {
    uint8_t *job = start_with_argument(exe, inner ? "memory-child" : "nested-worker");
    if (!job) return 2;
    int ready = wait_for_file(inner ? "memory-ready" : "inner-sampled");
    uint64_t running, resident;
    zdev_sample_compile_workers(&running, &resident);
    printf("live=%llu resident=%llu\n", (unsigned long long)running, (unsigned long long)resident);
    int sampled = touch(inner ? "inner-sampled" : "memory-sampled");
    int status = zdev_compile_reap(job, !(ready && sampled), NULL, NULL, NULL, NULL);
    return status != 0 || !ready || !sampled || running != 1 || resident < 55 * megabyte || resident > 110 * megabyte;
}

static int sample_orphan(const char *exe) {
    if (setenv("ZEO_FIXTURE_ORPHAN", "1", 1) != 0) return 7;
    const pid_t unrelated = fork();
    if (unrelated < 0) return 7;
    if (unrelated == 0) {
        if (setsid() < 0) _exit(8);
        _exit(memory_witness("unrelated-ready", "unrelated-sampled"));
    }
    const int failed = !wait_for_file("unrelated-ready") || sample_nested(exe, 0);
    int status;
    const int released = touch("unrelated-sampled");
    const int reaped = waitpid(unrelated, &status, 0) == unrelated;
    return failed || !released || !reaped || !WIFEXITED(status) || WEXITSTATUS(status) != 0;
}
#endif

int main(int argc, char **argv) {
#ifdef __linux__
    if (argc == 2) {
        if (strcmp(argv[1], "memory-child") == 0) return memory_child();
        if (strcmp(argv[1], "nested-worker") == 0) return sample_nested(argv[0], 1);
        if (strcmp(argv[1], "nested-sample") == 0) return sample_nested(argv[0], 0);
        if (strcmp(argv[1], "nested-orphan") == 0) return sample_orphan(argv[0]);
    }
#endif
    if (argc > 1) {
        for (unsigned i = 0; i < 30; ++i) delay();
        return 0;
    }
    NativeCompileJob *first = (NativeCompileJob *)start_worker(argv[0], "one");
    NativeCompileJob *second = (NativeCompileJob *)start_worker(argv[0], "two");
    if (!first || !second) return 2;
#ifdef _WIN32
    target = GetProcessId(first->process);
#else
    snprintf(target, sizeof(target), "/proc/%ld/statm", (long)first->process);
#endif
    delay();
    uint64_t running, resident;
    zdev_sample_compile_workers(&running, &resident);
    int ok = running == 2 && resident > 0 && resident != UINT64_MAX;
    for (mode = 1; mode <= 2; ++mode) {
        denied = 0;
        zdev_sample_compile_workers(&running, &resident);
        if (running != 2 || resident != UINT64_MAX || !denied) ok = 0;
    }
    mode = 0;
    zdev_sample_compile_workers(&running, &resident);
    if (running != 2 || resident == 0 || resident == UINT64_MAX) ok = 0;
    zdev_compile_reap((uint8_t *)first, 1, NULL, NULL, NULL, NULL);
    zdev_compile_reap((uint8_t *)second, 1, NULL, NULL, NULL, NULL);
    return ok ? 0 : 1;
}
