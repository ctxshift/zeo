#include "build_trace.c"
#ifdef __APPLE__
#include <unistd.h>
#endif

static int samples;
static int resident_available;

void zdev_sample_compile_workers(uint64_t *running, uint64_t *resident) {
    *running = samples++ == 0;
    *resident = *running ? (resident_available ? 2048 : UINT64_MAX) : 0;
#ifdef _WIN32
    Sleep(45);
#else
    struct timespec delay = {.tv_nsec = 45000000};
    nanosleep(&delay, NULL);
#endif
}

#ifdef __APPLE__
static volatile sig_atomic_t caught_pipe;

static void record_pipe(int signal_number) {
    (void)signal_number;
    caught_pipe = 1;
}

static int closed_trace(int custom_handler) {
    int channel[2];
    if (pipe(channel) != 0) return 3;
    close(channel[0]);
    if (dup2(channel[1], STDERR_FILENO) < 0) return 4;
    close(channel[1]);
    struct sigaction action = {0};
    action.sa_handler = custom_handler ? record_pipe : SIG_DFL;
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGPIPE, &action, NULL) != 0) return 5;
    static char buffer[16384];
    if (setvbuf(stderr, buffer, _IOFBF, sizeof buffer) != 0 || !zdev_trace_start()) return 6;
    zdev_trace_finish(0);
    struct sigaction current;
    if (sigaction(SIGPIPE, NULL, &current) != 0 || current.sa_handler != action.sa_handler) return 7;
    // Match libc++ teardown by flushing again after restoring the handler.
    (void)fflush(stderr);
    if (caught_pipe) return 8;
    return custom_handler && (raise(SIGPIPE) != 0 || !caught_pipe) ? 9 : 0;
}
#endif

int main(int argc, char **argv) {
#ifdef __APPLE__
    if (argc > 1 && strcmp(argv[1], "closed-default") == 0) return closed_trace(0);
    if (argc > 1 && strcmp(argv[1], "closed-handler") == 0) return closed_trace(1);
#endif
    (void)argv;
    resident_available = argc > 1;
    if (!zdev_trace_start()) return 2;
    unsigned job = zdev_trace_async_compile_begin((uint8_t *)"worker", 6);
    uintptr_t scope = zdev_trace_enter((uint8_t *)"compile_c", 9, NULL, 0);
    zdev_trace_async_compile_end(job, 42, 1024, 0);
    zdev_trace_child_usage(42);
    zdev_trace_leave(scope);
    zdev_trace_finish(1);
    return 0;
}
