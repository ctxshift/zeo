#ifndef _WIN32
#define _POSIX_C_SOURCE 200809L
#endif

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
#else
#include <errno.h>
#include <poll.h>
#include <time.h>
#include <unistd.h>
#endif

enum { HEADER_LIMIT = 8192, MESSAGE_LIMIT = 16 * 1024 * 1024 };

struct byte_stream {
    uint8_t *bytes;
    size_t size;
    size_t capacity;
};

static int append(struct byte_stream *stream, const uint8_t *bytes, size_t count) {
    if (count > SIZE_MAX - stream->size) return 0;
    size_t size = stream->size + count;
    if (size > stream->capacity) {
        size_t capacity = stream->capacity ? stream->capacity * 2 : 4096;
        if (capacity < size) capacity = size;
        uint8_t *storage = realloc(stream->bytes, capacity);
        if (!storage) return 0;
        stream->bytes = storage;
        stream->capacity = capacity;
    }
    memcpy(stream->bytes + stream->size, bytes, count);
    stream->size = size;
    return 1;
}

// One protocol loop owns stdin, stdout and this queue. A partial message is
// retained between readiness checks and is never dispatched before its body.
static struct byte_stream input;
static size_t body_start, body_size;

uint64_t zdev_lsp_monotonic_ms(void) {
#ifdef _WIN32
    LARGE_INTEGER freq, counter;
    if (!QueryPerformanceFrequency(&freq) || freq.QuadPart <= 0 || !QueryPerformanceCounter(&counter)) {
        return (uint64_t)GetTickCount64();
    }
    uint64_t f = (uint64_t)freq.QuadPart;
    uint64_t c = (uint64_t)counter.QuadPart;
    return (c / f) * 1000u + ((c % f) * 1000u) / f;
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)(ts.tv_nsec / 1000000u);
#endif
}

static int read_input(uint8_t *bytes, int wait) {
#ifdef _WIN32
    HANDLE pipe = GetStdHandle(STD_INPUT_HANDLE);
    DWORD count, available;
    DWORD requested = 4096;
    if (!wait && GetFileType(pipe) == FILE_TYPE_PIPE) {
        if (!PeekNamedPipe(pipe, NULL, 0, NULL, &available, NULL)) return -1;
        if (!available) return 0;
        if (available < requested) requested = available;
    }
    if (!ReadFile(pipe, bytes, requested, &count, NULL) || !count) return -1;
    return (int)count;
#else
    if (!wait) {
        struct pollfd descriptor = { STDIN_FILENO, POLLIN, 0 };
        int ready;
        do { ready = poll(&descriptor, 1, 0); } while (ready < 0 && errno == EINTR);
        if (ready <= 0) return ready;
    }
    ssize_t count;
    do { count = read(STDIN_FILENO, bytes, 4096); } while (count < 0 && errno == EINTR);
    return count > 0 ? (int)count : -1;
#endif
}

static int read_input_timeout(uint8_t *bytes, uint32_t timeout_ms) {
#ifdef _WIN32
    HANDLE pipe = GetStdHandle(STD_INPUT_HANDLE);
    DWORD count, available;
    DWORD requested = 4096;
    if (GetFileType(pipe) == FILE_TYPE_PIPE) {
        uint64_t deadline = zdev_lsp_monotonic_ms() + (uint64_t)timeout_ms;
        for (;;) {
            if (!PeekNamedPipe(pipe, NULL, 0, NULL, &available, NULL)) return -1;
            if (available > 0) {
                if (available < requested) requested = available;
                break;
            }
            if (zdev_lsp_monotonic_ms() >= deadline) return 0;
            Sleep(1);
        }
    }
    if (!ReadFile(pipe, bytes, requested, &count, NULL) || !count) return -1;
    return (int)count;
#else
    uint64_t deadline = zdev_lsp_monotonic_ms() + (uint64_t)timeout_ms;
    for (;;) {
        uint64_t now = zdev_lsp_monotonic_ms();
        int rem = now < deadline ? (int)(deadline - now) : 0;
        struct pollfd descriptor = { STDIN_FILENO, POLLIN, 0 };
        int ready = poll(&descriptor, 1, rem);
        if (ready < 0 && errno == EINTR) continue;
        if (ready <= 0) return ready;
        break;
    }
    ssize_t count;
    do { count = read(STDIN_FILENO, bytes, 4096); } while (count < 0 && errno == EINTR);
    return count > 0 ? (int)count : -1;
#endif
}

static uint8_t lower_ascii(uint8_t byte) {
    return byte >= 'A' && byte <= 'Z' ? (uint8_t)(byte + 'a' - 'A') : byte;
}

static int content_length(const uint8_t *line, size_t size, size_t *value) {
    static const char name[] = "content-length:";
    if (size < sizeof(name) - 1) return 0;
    size_t index = 0;
    for (; index < sizeof(name) - 1; ++index) {
        if (lower_ascii(line[index]) != (uint8_t)name[index]) return 0;
    }
    while (index < size && (line[index] == ' ' || line[index] == '\t')) ++index;
    if (index == size || line[index] < '0' || line[index] > '9') return -1;
    size_t length = 0;
    for (; index < size && line[index] >= '0' && line[index] <= '9'; ++index) {
        length = length * 10 + line[index] - '0';
        if (length > MESSAGE_LIMIT) return -1;
    }
    while (index < size && (line[index] == ' ' || line[index] == '\t')) ++index;
    if (index != size) return -1;
    *value = length;
    return 1;
}

// Positive results are body length plus one. 0 is would-block, -1 is EOF,
// and -2 is an invalid or truncated frame with no known next boundary.
static int32_t lsp_next_impl(int wait, int timed, uint32_t timeout_ms) {
    uint64_t deadline = timed ? zdev_lsp_monotonic_ms() + (uint64_t)timeout_ms : 0;
    for (;;) {
        if (!body_start) {
            size_t start = 0, length = 0;
            int found = 0;
            for (size_t end = 0; end < input.size && end < HEADER_LIMIT; ++end) {
                if (input.bytes[end] != '\n') continue;
                size_t size = end - start;
                if (size && input.bytes[end - 1] == '\r') --size;
                if (!size) {
                    if (!found) return -2;
                    body_start = end + 1;
                    body_size = length;
                    break;
                }
                int field = content_length(input.bytes + start, size, &length);
                if (field < 0 || (field && found)) return -2;
                found |= field;
                start = end + 1;
            }
            if (!body_start && input.size >= HEADER_LIMIT) return -2;
        }
        if (body_start && input.size - body_start >= body_size) {
            return (int32_t)body_size + 1;
        }
        uint8_t bytes[4096];
        int count;
        if (timed) {
            uint64_t now = zdev_lsp_monotonic_ms();
            uint32_t rem = now < deadline ? (uint32_t)(deadline - now) : 0;
            count = read_input_timeout(bytes, rem);
        } else {
            count = read_input(bytes, wait);
        }
        if (count > 0) {
            if (!append(&input, bytes, (size_t)count)) return -2;
        } else {
            return count < 0 && input.size ? -2 : count;
        }
    }
}

int32_t zdev_lsp_next(uint32_t wait) {
    return lsp_next_impl(wait != 0, 0, 0);
}

int32_t zdev_lsp_next_timeout(uint32_t timeout_ms) {
    return lsp_next_impl(0, 1, timeout_ms);
}

void zdev_lsp_take(uint8_t *output) {
    if (body_size) memcpy(output, input.bytes + body_start, body_size);
    size_t consumed = body_start + body_size;
    input.size -= consumed;
    memmove(input.bytes, input.bytes + consumed, input.size);
    body_start = 0;
    body_size = 0;
}

uint32_t zdev_lsp_send(uint8_t *data, uintptr_t size) {
#ifdef _WIN32
    HANDLE pipe = GetStdHandle(STD_OUTPUT_HANDLE);
    char header[64];
    int length = snprintf(header, sizeof(header), "Content-Length: %zu\r\n\r\n", (size_t)size);
    DWORD count;
    if (length < 0 || !WriteFile(pipe, header, (DWORD)length, &count, NULL)
        || count != (DWORD)length) return 0;
    while (size) {
        DWORD part = size > 65536 ? 65536 : (DWORD)size;
        if (!WriteFile(pipe, data, part, &count, NULL) || !count) return 0;
        data += count;
        size -= count;
    }
    return 1;
#else
    return fprintf(stdout, "Content-Length: %zu\r\n\r\n", (size_t)size) > 0
        && fwrite(data, 1, size, stdout) == size && fflush(stdout) == 0;
#endif
}

uint8_t *zdev_diagnostic_capture_open(void) {
    return calloc(1, sizeof(struct byte_stream));
}

uint32_t zdev_diagnostic_capture_append(uint8_t *capture, uint8_t *data, uintptr_t size) {
    struct byte_stream *stream = (void *)capture;
    return stream && append(stream, data, size) && append(stream, (const uint8_t *)"\n", 1);
}

uintptr_t zdev_diagnostic_capture_size(uint8_t *capture) {
    struct byte_stream *stream = (void *)capture;
    return stream ? stream->size : 0;
}

void zdev_diagnostic_capture_copy(uint8_t *capture, uint8_t *output) {
    struct byte_stream *stream = (void *)capture;
    if (stream && stream->size) memcpy(output, stream->bytes, stream->size);
}

void zdev_diagnostic_capture_close(uint8_t *capture) {
    struct byte_stream *stream = (void *)capture;
    if (stream) free(stream->bytes);
    free(stream);
}

uint32_t zdev_lsp_is_readonly(const uint8_t *path, uintptr_t len) {
    if (!path || len == 0 || len == SIZE_MAX) return 0;
#ifdef _WIN32
    char *utf8 = malloc(len + 1);
    if (!utf8) return 0;
    memcpy(utf8, path, len);
    utf8[len] = 0;
    int wlen = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8, -1, NULL, 0);
    wchar_t *wide = wlen > 0 ? malloc((size_t)wlen * sizeof *wide) : NULL;
    uint32_t ro = 0;
    if (wide && MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8, -1, wide, wlen) > 0) {
        DWORD attrs = GetFileAttributesW(wide);
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_READONLY) != 0) {
            ro = 1;
        }
    }
    free(wide);
    free(utf8);
    return ro;
#else
    char *buf = malloc(len + 1);
    if (!buf) return 0;
    memcpy(buf, path, len);
    buf[len] = 0;
    uint32_t ro = access(buf, W_OK) < 0 && (errno == EACCES || errno == EROFS) ? 1 : 0;
    free(buf);
    return ro;
#endif
}
