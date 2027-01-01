#ifndef _WIN32
#ifdef __linux__
#define _GNU_SOURCE
#elif defined(__APPLE__)
#define _DARWIN_C_SOURCE
#else
#define _XOPEN_SOURCE 700
#endif
#include <unistd.h>
#include <errno.h>

static int parent_first;
static int pending_group;
static int attempts;
static int simulate_parent_first(pid_t pid, pid_t group) {
    if (pending_group) {
        ++attempts;
        errno = EPERM;
        return -1;
    }
    if (!parent_first || pid != 0 || group != 0) return setpgid(pid, group);
    (void)setpgid(0, 0);
    errno = EPERM;
    return -1;
}
static pid_t observe_group(void) {
    if (pending_group) return attempts >= pending_group ? getpid() : -1;
    return getpgrp();
}
#define getpgrp observe_group
#define setpgid simulate_parent_first
#endif
#include "payload_path.c"

#ifdef _WIN32
int main(int argc, char **argv) {
    if (argc == 2) {
        HANDLE probe = (HANDLE)(uintptr_t)strtoull(argv[1], NULL, 10);
        return SetEvent(probe) ? 2 : 0;
    }
    SECURITY_ATTRIBUTES inherit = {sizeof(inherit), NULL, TRUE};
    HANDLE event = CreateEventW(&inherit, TRUE, FALSE, NULL);
    if (!event) return 3;
    uint8_t packed[4096];
    int size = snprintf((char *)packed, sizeof(packed), "%s%c.%cworker.log%c%llu", argv[0], 0, 0, 0,
                        (unsigned long long)(uintptr_t)event);
    int status = 4;
    if (size > 0 && (size_t)size < sizeof(packed)) {
        uint8_t *job = zdev_compile_spawn(packed, (uintptr_t)size + 1, 4, NULL, 0, 0);
        if (job) status = zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL);
    }
    if (WaitForSingleObject(event, 0) == WAIT_OBJECT_0) status = 5;
    CloseHandle(event);
    return status;
}
#else
static uint8_t *start(const char *exe, const char *tag, const char *first, const char *second) {
    uint8_t packed[4096];
    int size = snprintf((char *)packed, sizeof(packed), "%s%c.%c%s.log%c%s%c%s", exe, 0, 0, tag, 0, first, 0, second);
    if (size < 0 || (size_t)size >= sizeof(packed)) return NULL;
    return zdev_compile_spawn(packed, (uintptr_t)size + 1, 5, NULL, 0, 0);
}

static int witness(const char *tag, const char *script, int cancel, int expected) {
    uint8_t *job = start("/bin/sh", tag, "-c", script);
    if (cancel) {
        struct timespec delay = {.tv_nsec = 100000000};
        nanosleep(&delay, NULL);
    }
    return job && zdev_compile_reap(job, cancel, NULL, NULL, NULL, NULL) == expected;
}

static int mark(const char *path) {
    FILE *marker = fopen(path, "w");
    return marker && fclose(marker) == 0;
}

static int wait_for(const char *path) {
    for (unsigned i = 0; i < 400; ++i) {
        if (access(path, F_OK) == 0) return 1;
        struct timespec pause = {.tv_nsec = 5000000};
        nanosleep(&pause, NULL);
    }
    return 0;
}

static int nested(const char *mode) {
    if (strcmp(mode, "missing-scope") == 0) {
        if (unsetenv("ZEO_NATIVE_COMPILE_SCOPE") != 0) return 2;
        return start("/bin/sh", "unscoped", "-c", "exit 0") != NULL;
    }
    if (strcmp(mode, "ordinary") == 0) {
        if (!mark("blocked.log") || start("/bin/sh", "blocked", "-c", "exit 0")) return 3;
        if (!witness("inner-normal", "(sleep .5; touch inner-normal-late) & exit 0", 0, 0)) return 4;
        if (!witness("inner-failure", "(sleep .5; touch inner-failure-late) & exit 9", 0, 9)) return 5;
        if (!witness("inner-cancel", "(sleep .5; touch inner-cancel-late) & wait", 1, -1)) return 6;
        sleep(1);
        return access("inner-normal-late", F_OK) == 0 || access("inner-failure-late", F_OK) == 0 ||
            access("inner-cancel-late", F_OK) == 0;
    }
    if (strcmp(mode, "descriptors") == 0) {
        pid_t child = fork();
        if (child == 0) {
            if (setsid() < 0 || !mark("descriptor-copied")) _exit(2);
            sleep(1);
            _exit(mark("descriptor-closed") ? 0 : 3);
        }
        return child <= 0 || !wait_for("descriptor-copied");
    }
    if (strcmp(mode, "starting") == 0) {
        if (!mark("starting-ready")) return 7;
        return !witness("starting-compiler", "sleep .6; touch starting-late", 0, 0);
    }
    return !witness("active-compiler", "touch active-ready; sleep .6; touch active-late", 0, 0);
}

static int outer_cancel(const char *exe, const char *mode, const char *ready) {
    uint8_t *job = start(exe, mode, mode, "nested");
    const int started = job && wait_for(ready);
    return job && zdev_compile_reap(job, 1, NULL, NULL, NULL, NULL) == -1 && started;
}

int main(int argc, char **argv) {
    if (argc > 1) return nested(argv[1]);
    pending_group = 2;
    if (!compile_enter_group() || attempts != 2) return 14;
    attempts = 0;
    pending_group = 100;
    if (compile_enter_group() || attempts == 0) return 15;
    pending_group = 0;
    parent_first = 1;
    if (!witness("parent-first", "exit 0", 0, 0)) return 13;
    parent_first = 0;
    if (!witness("normal", "(sleep .5; touch normal-late) & exit 0", 0, 0)) return 1;
    if (!witness("failure", "(sleep .5; touch failure-late) & exit 9", 0, 9)) return 2;
    uint8_t *job = start(argv[0], "outer", "ordinary", "nested");
    if (!job || zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL) != 0) return 8;
    job = start(argv[0], "missing-scope", "missing-scope", "nested");
    if (!job || zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL) != 0) return 8;
    if (!outer_cancel(argv[0], "starting", "starting-ready") ||
        !outer_cancel(argv[0], "active", "active-ready")) return 9;
    job = start(argv[0], "descriptors", "descriptors", "nested");
    uint8_t *overlap = start("/bin/sh", "overlap", "-c", "sleep .2; touch overlap-done; exit 23");
    if (!job || zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL) != 0 || access("descriptor-closed", F_OK) == 0) return 10;
    if (!overlap || zdev_compile_reap(overlap, 0, NULL, NULL, NULL, NULL) != 23 || access("overlap-done", F_OK) != 0) return 11;
    if (!wait_for("descriptor-closed")) return 12;
    return access("normal-late", F_OK) == 0 || access("failure-late", F_OK) == 0 ||
        access("starting-late", F_OK) == 0 || access("active-late", F_OK) == 0;
}
#endif
