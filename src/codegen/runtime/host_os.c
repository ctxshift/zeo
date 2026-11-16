/* Host OS primitives: std.env, std.io, std.fs, std.time. */
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <stdlib.h>
#else
#if !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#endif

extern int zeo_process_argc;
extern char **zeo_process_argv;

typedef struct {
    intptr_t handle;
} zeo_file;

/* IoError tags:
 * 0 = NotFound, 1 = PermissionDenied, 2 = AlreadyExists,
 * 3 = InvalidInput, 4 = UnexpectedEof, 5 = BrokenPipe, 6 = Other
 */
static inline const char *zeo_host_cstr(zeo_slice text, char *stack_buf, size_t stack_cap, bool *heap_allocated) {
    *heap_allocated = false;
    for (uintptr_t i = 0; i < text.length; ++i) {
        if (text.data[i] == 0) return NULL;
    }
    char *out = stack_buf;
    if (text.length + 1 > stack_cap) {
        out = (char *)malloc((size_t)text.length + 1);
        if (!out) return NULL;
        *heap_allocated = true;
    }
    if (text.length > 0) memcpy(out, text.data, (size_t)text.length);
    out[text.length] = '\0';
    return out;
}

static inline uintptr_t zeo_env_arg_count(void) {
    return (zeo_process_argc > 0) ? (uintptr_t)zeo_process_argc : 0;
}

static inline bool zeo_env_arg_at(uintptr_t index, zeo_slice_mut buf, uintptr_t *out_len) {
    if (zeo_process_argv == NULL || zeo_process_argc <= 0 || index >= (uintptr_t)zeo_process_argc) {
        return false;
    }
    const char *arg = zeo_process_argv[index];
    if (arg == NULL) return false;
    size_t len = strlen(arg);
    if (len > buf.length) return false;
    if (len > 0) memcpy(buf.data, arg, len);
    *out_len = (uintptr_t)len;
    return true;
}

#if defined(_WIN32)
static inline uint32_t zeo_win32_io_error(DWORD err) {
    switch (err) {
        case ERROR_FILE_NOT_FOUND:
        case ERROR_PATH_NOT_FOUND:
            return 0;
        case ERROR_ACCESS_DENIED:
        case ERROR_SHARING_VIOLATION:
            return 1;
        case ERROR_FILE_EXISTS:
        case ERROR_ALREADY_EXISTS:
            return 2;
        case ERROR_INVALID_PARAMETER:
        case ERROR_INVALID_NAME:
            return 3;
        case ERROR_HANDLE_EOF:
            return 4;
        case ERROR_BROKEN_PIPE:
        case ERROR_NO_DATA:
            return 5;
        default:
            return 6;
    }
}

static inline bool zeo_env_var(zeo_slice name, zeo_slice_mut buf, uintptr_t *out_len) {
    char stack_name[512];
    bool heap_name = false;
    const char *cname = zeo_host_cstr(name, stack_name, sizeof(stack_name), &heap_name);
    if (cname == NULL) return false;
    DWORD needed = GetEnvironmentVariableA(cname, NULL, 0);
    if (needed == 0) {
        DWORD err = GetLastError();
        if (heap_name) free((void *)cname);
        if (err == ERROR_ENVVAR_NOT_FOUND) return false;
        *out_len = 0;
        return true;
    }
    uintptr_t val_len = (uintptr_t)(needed - 1);
    if (val_len > buf.length) {
        if (heap_name) free((void *)cname);
        return false;
    }
    if (val_len == 0) {
        if (heap_name) free((void *)cname);
        *out_len = 0;
        return true;
    }
    char stack_val[1024];
    bool heap_val = false;
    char *tmp = stack_val;
    if (needed > sizeof(stack_val)) {
        tmp = (char *)malloc((size_t)needed);
        if (tmp == NULL) {
            if (heap_name) free((void *)cname);
            return false;
        }
        heap_val = true;
    }
    DWORD got = GetEnvironmentVariableA(cname, tmp, needed);
    if (heap_name) free((void *)cname);
    if (got == 0 || got >= needed) {
        if (heap_val) free(tmp);
        return false;
    }
    memcpy(buf.data, tmp, (size_t)got);
    if (heap_val) free(tmp);
    *out_len = (uintptr_t)got;
    return true;
}

static inline bool zeo_io_write_handle(HANDLE h, zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    if (h == INVALID_HANDLE_VALUE || h == NULL) {
        *out_err = 5;
        return false;
    }
    if (data.length == 0) {
        *out_written = 0;
        return true;
    }
    DWORD to_write = data.length > 0xFFFFFFFFu ? 0xFFFFFFFFu : (DWORD)data.length;
    DWORD written = 0;
    if (!WriteFile(h, data.data, to_write, &written, NULL)) {
        *out_err = zeo_win32_io_error(GetLastError());
        return false;
    }
    *out_written = (uintptr_t)written;
    return true;
}

static inline bool zeo_io_stdout_write(zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    return zeo_io_write_handle(GetStdHandle(STD_OUTPUT_HANDLE), data, out_written, out_err);
}

static inline bool zeo_io_stderr_write(zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    return zeo_io_write_handle(GetStdHandle(STD_ERROR_HANDLE), data, out_written, out_err);
}

static inline bool zeo_io_stdin_read(zeo_slice_mut buf, uintptr_t *out_read, uint32_t *out_err) {
    HANDLE h = GetStdHandle(STD_INPUT_HANDLE);
    if (h == INVALID_HANDLE_VALUE || h == NULL) {
        *out_err = 5;
        return false;
    }
    if (buf.length == 0) {
        *out_read = 0;
        return true;
    }
    DWORD to_read = buf.length > 0xFFFFFFFFu ? 0xFFFFFFFFu : (DWORD)buf.length;
    DWORD read_bytes = 0;
    if (!ReadFile(h, buf.data, to_read, &read_bytes, NULL)) {
        DWORD err = GetLastError();
        if (err == ERROR_BROKEN_PIPE || err == ERROR_HANDLE_EOF) {
            *out_read = 0;
            return true;
        }
        *out_err = zeo_win32_io_error(err);
        return false;
    }
    *out_read = (uintptr_t)read_bytes;
    return true;
}

static inline bool zeo_fs_open_read(zeo_slice path, zeo_file *out_file, uint32_t *out_err) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) {
        *out_err = 3;
        return false;
    }
    HANDLE h = CreateFileA(
        cpath,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        NULL,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        NULL
    );
    if (heap_path) free((void *)cpath);
    if (h == INVALID_HANDLE_VALUE) {
        *out_err = zeo_win32_io_error(GetLastError());
        return false;
    }
    out_file->handle = (intptr_t)h;
    return true;
}

static inline bool zeo_fs_open_write(zeo_slice path, zeo_file *out_file, uint32_t *out_err) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) {
        *out_err = 3;
        return false;
    }
    HANDLE h = CreateFileA(
        cpath,
        GENERIC_WRITE,
        FILE_SHARE_READ,
        NULL,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        NULL
    );
    if (heap_path) free((void *)cpath);
    if (h == INVALID_HANDLE_VALUE) {
        *out_err = zeo_win32_io_error(GetLastError());
        return false;
    }
    out_file->handle = (intptr_t)h;
    return true;
}

static inline bool zeo_fs_read(zeo_file *file, zeo_slice_mut buf, uintptr_t *out_read, uint32_t *out_err) {
    if (buf.length == 0) {
        *out_read = 0;
        return true;
    }
    DWORD to_read = buf.length > 0xFFFFFFFFu ? 0xFFFFFFFFu : (DWORD)buf.length;
    DWORD read_bytes = 0;
    if (!ReadFile((HANDLE)file->handle, buf.data, to_read, &read_bytes, NULL)) {
        DWORD err = GetLastError();
        if (err == ERROR_HANDLE_EOF || err == ERROR_BROKEN_PIPE) {
            *out_read = 0;
            return true;
        }
        *out_err = zeo_win32_io_error(err);
        return false;
    }
    *out_read = (uintptr_t)read_bytes;
    return true;
}

static inline bool zeo_fs_write(zeo_file *file, zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    return zeo_io_write_handle((HANDLE)file->handle, data, out_written, out_err);
}

static inline bool zeo_fs_size(const zeo_file *file, uint64_t *out_size, uint32_t *out_err) {
    LARGE_INTEGER sz;
    if (!GetFileSizeEx((HANDLE)file->handle, &sz)) {
        *out_err = zeo_win32_io_error(GetLastError());
        return false;
    }
    *out_size = (uint64_t)sz.QuadPart;
    return true;
}

static inline bool zeo_fs_exists(zeo_slice path) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) return false;
    DWORD attrs = GetFileAttributesA(cpath);
    if (heap_path) free((void *)cpath);
    return attrs != INVALID_FILE_ATTRIBUTES;
}

static inline void zeo_fs_close(zeo_file file) {
    if (file.handle != (intptr_t)INVALID_HANDLE_VALUE) {
        CloseHandle((HANDLE)file.handle);
    }
}

static inline uint64_t zeo_time_monotonic_ns(void) {
    LARGE_INTEGER freq, counter;
    QueryPerformanceFrequency(&freq);
    QueryPerformanceCounter(&counter);
    uint64_t q = (uint64_t)counter.QuadPart;
    uint64_t f = (uint64_t)freq.QuadPart;
    return (q / f) * 1000000000ULL + ((q % f) * 1000000000ULL) / f;
}

static inline void zeo_time_sleep_ms(uint64_t ms) {
    while (ms > 0) {
        DWORD chunk = ms > 0xFFFFFFFFULL ? 0xFFFFFFFFu : (DWORD)ms;
        Sleep(chunk);
        ms -= (uint64_t)chunk;
    }
}
#else
static inline uint32_t zeo_posix_io_error(int err) {
    switch (err) {
        case ENOENT:
            return 0;
        case EACCES:
        case EPERM:
            return 1;
        case EEXIST:
            return 2;
        case EINVAL:
            return 3;
        case EPIPE:
            return 5;
        default:
            return 6;
    }
}

static inline bool zeo_env_var(zeo_slice name, zeo_slice_mut buf, uintptr_t *out_len) {
    char stack_name[512];
    bool heap_name = false;
    const char *cname = zeo_host_cstr(name, stack_name, sizeof(stack_name), &heap_name);
    if (cname == NULL) return false;
    const char *val = getenv(cname);
    if (heap_name) free((void *)cname);
    if (val == NULL) return false;
    size_t len = strlen(val);
    if (len > buf.length) return false;
    if (len > 0) memcpy(buf.data, val, len);
    *out_len = (uintptr_t)len;
    return true;
}

static inline bool zeo_posix_write_fd(int fd, zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    if (data.length == 0) {
        *out_written = 0;
        return true;
    }
    ssize_t n;
    do {
        n = write(fd, data.data, (size_t)data.length);
    } while (n < 0 && errno == EINTR);
    if (n < 0) {
        *out_err = zeo_posix_io_error(errno);
        return false;
    }
    *out_written = (uintptr_t)n;
    return true;
}

static inline bool zeo_posix_read_fd(int fd, zeo_slice_mut buf, uintptr_t *out_read, uint32_t *out_err) {
    if (buf.length == 0) {
        *out_read = 0;
        return true;
    }
    ssize_t n;
    do {
        n = read(fd, buf.data, (size_t)buf.length);
    } while (n < 0 && errno == EINTR);
    if (n < 0) {
        *out_err = zeo_posix_io_error(errno);
        return false;
    }
    *out_read = (uintptr_t)n;
    return true;
}

static inline bool zeo_io_stdout_write(zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    return zeo_posix_write_fd(STDOUT_FILENO, data, out_written, out_err);
}

static inline bool zeo_io_stderr_write(zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    return zeo_posix_write_fd(STDERR_FILENO, data, out_written, out_err);
}

static inline bool zeo_io_stdin_read(zeo_slice_mut buf, uintptr_t *out_read, uint32_t *out_err) {
    return zeo_posix_read_fd(STDIN_FILENO, buf, out_read, out_err);
}

static inline bool zeo_fs_open_read(zeo_slice path, zeo_file *out_file, uint32_t *out_err) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) {
        *out_err = 3;
        return false;
    }
    int fd;
    do {
        fd = open(cpath, O_RDONLY);
    } while (fd < 0 && errno == EINTR);
    if (heap_path) free((void *)cpath);
    if (fd < 0) {
        *out_err = zeo_posix_io_error(errno);
        return false;
    }
    out_file->handle = (intptr_t)fd;
    return true;
}

static inline bool zeo_fs_open_write(zeo_slice path, zeo_file *out_file, uint32_t *out_err) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) {
        *out_err = 3;
        return false;
    }
    int fd;
    do {
        fd = open(cpath, O_WRONLY | O_CREAT | O_TRUNC, 0666);
    } while (fd < 0 && errno == EINTR);
    if (heap_path) free((void *)cpath);
    if (fd < 0) {
        *out_err = zeo_posix_io_error(errno);
        return false;
    }
    out_file->handle = (intptr_t)fd;
    return true;
}

static inline bool zeo_fs_read(zeo_file *file, zeo_slice_mut buf, uintptr_t *out_read, uint32_t *out_err) {
    return zeo_posix_read_fd((int)file->handle, buf, out_read, out_err);
}

static inline bool zeo_fs_write(zeo_file *file, zeo_slice data, uintptr_t *out_written, uint32_t *out_err) {
    return zeo_posix_write_fd((int)file->handle, data, out_written, out_err);
}

static inline bool zeo_fs_size(const zeo_file *file, uint64_t *out_size, uint32_t *out_err) {
    struct stat st;
    if (fstat((int)file->handle, &st) != 0) {
        *out_err = zeo_posix_io_error(errno);
        return false;
    }
    *out_size = (uint64_t)st.st_size;
    return true;
}

static inline bool zeo_fs_exists(zeo_slice path) {
    char stack_path[1024];
    bool heap_path = false;
    const char *cpath = zeo_host_cstr(path, stack_path, sizeof(stack_path), &heap_path);
    if (cpath == NULL) return false;
    struct stat st;
    int rc = stat(cpath, &st);
    if (heap_path) free((void *)cpath);
    return rc == 0;
}

static inline void zeo_fs_close(zeo_file file) {
    if (file.handle >= 0) {
        close((int)file.handle);
    }
}

static inline uint64_t zeo_time_monotonic_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static inline void zeo_time_sleep_ms(uint64_t ms) {
    struct timespec req, rem;
    req.tv_sec = (time_t)(ms / 1000ULL);
    req.tv_nsec = (long)((ms % 1000ULL) * 1000000ULL);
    while (nanosleep(&req, &rem) == -1 && errno == EINTR) {
        req = rem;
    }
}
#endif
