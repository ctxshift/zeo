#define _GNU_SOURCE
#ifdef __APPLE__
#define _DARWIN_C_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <unistd.h>
#include <sys/wait.h>

static int wait_error;
static pid_t released_child;

static int inject_wait_error(idtype_t kind, id_t pid, siginfo_t *status, int options) {
    if (wait_error && access("fault-ready", F_OK) == 0) {
        const int injected = wait_error;
        wait_error = 0;
        if (injected == ECHILD) {
            pid_t result;
            do { result = waitpid((pid_t)pid, NULL, 0); } while (result < 0 && errno == EINTR);
            if (result != (pid_t)pid) return -1;
            released_child = result;
        }
        errno = injected;
        return -1;
    }
    return waitid(kind, pid, status, options);
}

static int observe_kill(pid_t pid, int signal_number) {
    if (released_child && (pid == released_child || pid == -released_child)) {
        const int marker = open("fault-signalled-released", O_CREAT | O_WRONLY, 0600);
        if (marker >= 0) close(marker);
        errno = ESRCH;
        return -1;
    }
    return kill(pid, signal_number);
}

#define waitid inject_wait_error
#define kill observe_kill
#define main fixture_main
#include "compile_process.c"
#undef main
#undef kill
#undef waitid

static int disposition(int no_wait) {
    struct sigaction current;
    if (sigaction(SIGCHLD, NULL, &current) != 0) return 0;
    return no_wait ? current.sa_handler == SIG_DFL && (current.sa_flags & SA_NOCLDWAIT) != 0 : current.sa_handler == SIG_IGN;
}

static int inherited(int no_wait) {
    struct sigaction unusual = {0};
    unusual.sa_handler = no_wait ? SIG_DFL : SIG_IGN;
    unusual.sa_flags = no_wait ? SA_NOCLDWAIT : 0;
    sigemptyset(&unusual.sa_mask);
    if (sigaction(SIGCHLD, &unusual, NULL) != 0) return 2;
    uint8_t *a = start("/bin/sh", "one", "-c", "(sleep .5; touch late1) & exit 9");
    uint8_t *b = start("/bin/sh", "two", "-c", "(sleep .5; touch late2) & exit 8");
    if (!a || !b) return 3;
    if (disposition(no_wait)) return 4;
    if (zdev_compile_reap(a, 0, NULL, NULL, NULL, NULL) != 9 || disposition(no_wait)) return 5;
    if (zdev_compile_reap(b, 0, NULL, NULL, NULL, NULL) != 8 || !disposition(no_wait)) return 6;
    sleep(1);
    return access("late1", F_OK) == 0 || access("late2", F_OK) == 0;
}

static int fault(int injected, int nested) {
    const char *script = injected == EINVAL ? "touch fault-ready; sleep .5; touch fault-late" :
        "touch fault-ready; exit 9";
    // Nested guardians inherit the fault setting at fork and inject only once
    // their own compiler is running. The enclosing driver clears its copy.
    wait_error = nested ? injected : 0;
    uint8_t *job = start("/bin/sh", "fault", "-c", script);
    if (!job) return 7;
    wait_error = 0;
    const int started = wait_for("fault-ready");
    wait_error = nested ? 0 : injected;
    const int status = zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL);
    return !started || status != (injected == EINTR ? 9 : -1) || wait_error != 0;
}

int main(int argc, char **argv) {
    const char *mode = getenv("ZEO_FIXTURE_WAIT_ERROR");
    const int injected = mode && strcmp(mode, "eintr") == 0 ? EINTR :
        (mode && strcmp(mode, "echild") == 0 ? ECHILD : EINVAL);
    if (argc > 1 && strcmp(argv[1], "top-fault") == 0) {
        const int failed = fault(injected, 0);
        sleep(1);
        return failed || access("fault-late", F_OK) == 0 || access("fault-signalled-released", F_OK) == 0;
    }
    if (argc > 1 && strcmp(argv[1], "nested-fault") == 0)
        return fault(injected, 1);
    if (argc > 1) return inherited(strcmp(argv[1], "nocldwait") == 0);
    if (getenv("ZEO_FIXTURE_WAIT_FAULT")) {
        uint8_t *job = start(argv[0], "outer", "nested-fault", "inner");
        const int status = job ? zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL) : -1;
        sleep(1);
        return status != 0 || access("fault-late", F_OK) == 0 || access("fault-signalled-released", F_OK) == 0;
    }
    uint8_t *job = start(argv[0], "outer", getenv("ZEO_FIXTURE_NOCLDWAIT") ? "nocldwait" : "ignore", "inner");
    return job ? zdev_compile_reap(job, 0, NULL, NULL, NULL, NULL) : 9;
}
