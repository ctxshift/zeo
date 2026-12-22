#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif

#include <errno.h>
#include <stddef.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

static int capture_error;
static int child_exited;

static ssize_t capture_read(int fd, void *data, size_t size) {
    if (child_exited && capture_error) {
        errno = capture_error;
        capture_error = 0;
        return -1;
    }
    return read(fd, data, size);
}

static pid_t capture_waitpid(pid_t child, int *status, int flags) {
    if (flags & WNOHANG) {
        // The child writes less than a pipe buffer. Let it finish before the final drain.
        siginfo_t event;
        int ready;
        do {
            ready = waitid(P_PID, child, &event, WEXITED | WNOWAIT);
        } while (ready < 0 && errno == EINTR);
        if (ready < 0) return -1;
    }
    const pid_t done = waitpid(child, status, flags);
    child_exited = done == child;
    return done;
}

#define read capture_read
#define waitpid capture_waitpid
#include "payload_path.c"
#undef waitpid
#undef read

int main(int argc, char **argv) {
    (void)argv;
    if (argc > 1) {
        if (write(STDOUT_FILENO, "direct", 6) != 6 || write(STDERR_FILENO, "err", 3) != 3) return 17;
        return 23;
    }
    const int faults[] = {0, EINTR, EIO};
    for (size_t index = 0; index < sizeof(faults) / sizeof(faults[0]); ++index) {
        child_exited = 0;
        capture_error = faults[index];
        uint8_t command[] = "./test_capture\0.\0\0\0child";
        uint8_t out[64], err[64];
        const NativeTestOutcome result = zdev_run_test_case(command, sizeof(command), out, err, sizeof(out));
        if (capture_error) return 19;
        if (faults[index] == EIO) {
            if (result.kind != PROCESS_FAILED) return 20;
        } else if (result.kind != PROCESS_EXITED || result.code != 23 ||
            result.stdout_size != 6 || result.stderr_size != 3 ||
            memcmp(out, "direct", 6) != 0 || memcmp(err, "err", 3) != 0) return 21;
    }
    return 0;
}
