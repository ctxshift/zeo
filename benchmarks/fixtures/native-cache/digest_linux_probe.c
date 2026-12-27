#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static uint32_t opens;
static uint32_t consumed;
static int digest_fd = -1;
static int interrupted;

static int fault_is(const char *mode) {
    const char *fault = getenv("ZEO_DIGEST_TEST_FAULT");
    return fault && strcmp(fault, mode) == 0;
}

static int probe_open(const char *path, int flags, ...) {
    ++opens;
    if (fault_is("open")) {
        errno = EACCES;
        return -1;
    }
    int mode = 0;
    if (flags & O_CREAT) {
        va_list args;
        va_start(args, flags);
        mode = va_arg(args, int);
        va_end(args);
    }
    const int replaced = fault_is("replaced");
    digest_fd = open(replaced ? "replacement.bin" : path, flags, mode);
    if (replaced && digest_fd < 0) _exit(18);
    return digest_fd;
}

static ssize_t probe_read(int fd, void *bytes, size_t length) {
    if (fd == digest_fd && !interrupted && fault_is("interrupted")) {
        interrupted = 1;
        errno = EINTR;
        return -1;
    }
    ssize_t count = read(fd, bytes, length);
    if (count > 0 && fd == digest_fd && fault_is("read")) {
        consumed = 1;
        errno = EIO;
        return -1;
    }
    return count;
}

static int probe_close(int fd) {
    int result = close(fd);
    if (fd == digest_fd && fault_is("close")) {
        errno = EIO;
        return -1;
    }
    return result;
}

#define open probe_open
#define read probe_read
#define close probe_close
#include "payload_path.c"
#undef open
#undef read
#undef close

uint32_t zdev_digest_probe_opens(void) { return opens; }
uint32_t zdev_digest_probe_consumed(void) { return consumed; }

int32_t zdev_digest_probe_pipe(void) {
    uint8_t name[] = "digest.fifo";
    uint8_t digest[64];
    if (mkfifo((const char *)name, 0600) != 0) return 10;
    if (zdev_proof_file_hash(name, sizeof(name) - 1, digest, 1) != 2 || opens != 0) return 11;
    int reader = open((const char *)name, O_RDONLY | O_NONBLOCK);
    int writer = open((const char *)name, O_WRONLY | O_NONBLOCK);
    char bytes[4];
    int ok = reader >= 0 && writer >= 0 && write(writer, "once", 4) == 4 &&
             read(reader, bytes, sizeof(bytes)) == 4 && memcmp(bytes, "once", 4) == 0;
    if (writer >= 0) close(writer);
    if (reader >= 0) close(reader);
    return ok ? 0 : 12;
}

int32_t zdev_digest_probe_running_image(const uint8_t *path, uintptr_t length) {
    (void)path;
    (void)length;
    uint8_t digest[64];
    if (!zdev_running_image_hash(digest)) return 16;
    return printf("%.*s\n", (int)sizeof(digest), (const char *)digest) < 0 ? 17 : 0;
}
