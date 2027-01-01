typedef struct {
    int life_read, life_write;
    int lease_read, lease_write;
} CompileScope;

typedef struct {
    int life, lease;
} CompileParent;

static void compile_close(int *fd) {
    if (*fd >= 0) close(*fd);
    *fd = -1;
}

static int compile_pipe(int fd[2]) {
    if (pipe(fd) != 0) return 0;
    fd[0] = compile_redirect_fd(fd[0]);
    fd[1] = compile_redirect_fd(fd[1]);
    if (fd[0] >= 0 && fd[1] >= 0 &&
        fcntl(fd[0], F_SETFD, FD_CLOEXEC) == 0 &&
        fcntl(fd[1], F_SETFD, FD_CLOEXEC) == 0) return 1;
    compile_close(&fd[0]);
    compile_close(&fd[1]);
    return 0;
}

static void compile_scope_close(CompileScope *scope) {
    compile_close(&scope->life_read);
    compile_close(&scope->life_write);
    compile_close(&scope->lease_read);
    compile_close(&scope->lease_write);
}

static int compile_scope_open(CompileScope *scope, const char *transcript) {
    *scope = (CompileScope){-1, -1, -1, -1};
    char path[PATH_CAPACITY];
    const char *basename = strrchr(transcript, '/');
    size_t parent = basename ? (size_t)(basename + 1 - transcript) : 0;
    if (parent >= sizeof(path)) return 0;
    int size = snprintf(path, sizeof(path), "%.*s.lease-XXXXXX", (int)parent, transcript);
    if (size < 0 || (size_t)size >= sizeof(path)) return 0;
    int fd[2];
    if (!compile_pipe(fd)) return 0;
    scope->life_read = fd[0];
    scope->life_write = fd[1];
    int writable = mkstemp(path);
    if (writable >= 0) {
        scope->lease_write = compile_redirect_fd(writable);
        scope->lease_read = compile_redirect_fd(open(path, O_RDONLY | O_CLOEXEC));
        int unlinked = unlink(path);
        if (unlinked == 0 && scope->lease_write >= 0 && scope->lease_read >= 0 &&
            fcntl(scope->lease_write, F_SETFD, FD_CLOEXEC) == 0) return 1;
    }
    compile_scope_close(scope);
    return 0;
}

static CompileParent compile_parent_scope(void) {
    CompileParent parent = {-1, -1};
    const char *binding = getenv("ZEO_NATIVE_COMPILE_SCOPE");
    int life, lease;
    char extra;
    struct stat life_stat, lease_stat;
    if (binding && sscanf(binding, "%d:%d%c", &life, &lease, &extra) == 2 &&
        life > STDERR_FILENO && lease > STDERR_FILENO && life != lease &&
        fstat(life, &life_stat) == 0 && S_ISFIFO(life_stat.st_mode) &&
        fstat(lease, &lease_stat) == 0 && S_ISREG(lease_stat.st_mode) &&
        (fcntl(life, F_GETFL) & O_ACCMODE) == O_RDONLY &&
        (fcntl(lease, F_GETFL) & O_ACCMODE) == O_RDONLY) {
        parent = (CompileParent){life, lease};
    }
    return parent;
}

static int compile_lock(int fd, short kind) {
    struct flock lock = {.l_type = kind, .l_whence = SEEK_SET, .l_start = 0, .l_len = 1};
    return fcntl(fd, F_SETLK, &lock) == 0;
}

static int compile_scope_retire(CompileScope *scope, pid_t group) {
    compile_close(&scope->life_write);
    if (group > 0) kill(-group, SIGKILL);
    // A nested guardian holds a process-owned lease until its child tree is
    // retired. Duplicated read-only descriptors do not keep the lease alive.
    for (unsigned attempt = 0; attempt < 400; ++attempt) {
        if (compile_lock(scope->lease_write, F_WRLCK)) {
            compile_scope_close(scope);
            return 1;
        }
        if (errno != EAGAIN && errno != EACCES && errno != EINTR) break;
        struct timespec delay = {.tv_nsec = 5000000};
        nanosleep(&delay, NULL);
    }
    compile_scope_close(scope);
    return 0;
}

static int compile_scope_alive(int outer, int control, int timeout) {
    struct pollfd watch[2] = {{.fd = outer, .events = POLLIN}, {.fd = control, .events = POLLIN}};
    return poll(watch, 2, timeout) == 0;
}

static volatile sig_atomic_t compile_guard_interrupted;

static void interrupt_compile_guard(int signal_number) {
    (void)signal_number;
    compile_guard_interrupted = 1;
}

static int compile_enter_group(void) {
    // On macOS a concurrent parent setpgid can yield EPERM before the
    // child observes its new group. Never exec on an unverified failure.
    for (int attempt = 0; attempt < 3; ++attempt) {
        if (setpgid(0, 0) == 0) return 1;
        if (errno != EPERM) return 0;
        if (getpgrp() == getpid()) return 1;
        if (attempt < 2) {
            const struct timespec delay = {.tv_nsec = 1000000};
            nanosleep(&delay, NULL);
        }
    }
    return 0;
}

static void compile_exec(char **args, const char *cwd, char **environment, int in, int out,
                         const CompileScope *scope, const sigset_t *prior) {
    sigaction(SIGINT, &compile_prior_int, NULL);
    sigaction(SIGTERM, &compile_prior_term, NULL);
    if (!compile_enter_group() || sigprocmask(SIG_SETMASK, prior, NULL) ||
        fcntl(scope->life_read, F_SETFD, 0) || fcntl(scope->lease_read, F_SETFD, 0) ||
        dup2(in, STDIN_FILENO) < 0 || dup2(out, STDOUT_FILENO) < 0 ||
        dup2(out, STDERR_FILENO) < 0 || chdir(cwd)) _exit(127);
    environ = environment;
    execvp(args[2], args + 2);
    _exit(127);
}

static void compile_guard(char **args, const char *cwd, char **environment, int in, int out,
                          CompileScope scope, CompileParent parent, int control, int result_fd,
                          const sigset_t *prior) {
    struct sigaction action = {0};
    action.sa_handler = interrupt_compile_guard;
    sigemptyset(&action.sa_mask);
    int32_t code = -1;
    pid_t child = -1;
    int observation_failed = 0;
    // Acquire the enclosing scope's lease before starting a new process group.
    // After retirement closes the lifetime pipe, a delayed guardian cannot
    // launch a child even if it obtains a lease before the file is reclaimed.
    if (compile_enter_group() &&
        sigaction(SIGINT, &action, NULL) == 0 && sigaction(SIGTERM, &action, NULL) == 0 &&
        sigprocmask(SIG_SETMASK, prior, NULL) == 0 &&
        compile_lock(parent.lease, F_RDLCK) && !compile_guard_interrupted &&
        compile_scope_alive(parent.life, control, 0)) {
        child = fork();
        if (child == 0) {
            close(scope.life_write);
            close(scope.lease_write);
            close(parent.life);
            close(parent.lease);
            compile_exec(args, cwd, environment, in, out, &scope, prior);
        }
        if (child > 0) {
            // Both sides establish the group before the child's tool can run.
            setpgid(child, child);
            while (!compile_guard_interrupted && compile_scope_alive(parent.life, control, 0)) {
                siginfo_t status = {0};
                if (waitid(P_PID, (id_t)child, &status, WEXITED | WNOWAIT | WNOHANG) != 0) {
                    if (errno == EINTR) continue;
                    observation_failed = 1;
                    if (errno == ECHILD) child = -1;
                    break;
                }
                if (status.si_pid || !compile_scope_alive(parent.life, control, 10)) break;
            }
        }
    }
    const int retired = compile_scope_retire(&scope, child);
    if (child > 0) {
        int status;
        pid_t done;
        do { done = waitpid(child, &status, 0); } while (done < 0 && errno == EINTR);
        if (retired && !observation_failed && !compile_guard_interrupted && done == child && WIFEXITED(status))
            code = WEXITSTATUS(status);
    }
    // The parent may already have retired its wrapper. In that case there is
    // no reader, and all of this guardian's descendants are already retired.
    const ssize_t written = write(result_fd, &code, sizeof(code));
    _exit(written == sizeof(code) ? 0 : 1);
}
