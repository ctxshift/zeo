#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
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
static int replaced_image;
static int image_read;
static unsigned image_stats;
static int provider_failed;
static int provider_finished;
static char image_path[4096];

static int fault_is(const char *mode) {
    const char *fault = getenv("ZEO_DIGEST_TEST_FAULT");
    return fault && strcmp(fault, mode) == 0;
}

static void replace_image(void) {
    if (rename("replacement.bin", image_path) != 0) _exit(18);
    replaced_image = 1;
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
    if (fault_is("image-replace-before")) replace_image();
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
    if (fd == digest_fd && image_read && fault_is("image-short")) return 0;
    ssize_t count = read(fd, bytes, length);
    if (count > 0 && fd == digest_fd && image_path[0]) {
        image_read = 1;
        if (!replaced_image && fault_is("image-replace-during")) replace_image();
        if (image_stats == 3 && fault_is("image-change-bytes")) ((uint8_t *)bytes)[0] ^= 1;
    }
    if (count > 0 && fd == digest_fd && fault_is("read")) {
        consumed = 1;
        errno = EIO;
        return -1;
    }
    return count;
}

static int probe_fstat(int fd, struct stat *status) {
    int result = fstat(fd, status);
    if (result == 0 && fd == digest_fd && image_path[0]) {
        ++image_stats;
        // A byte edit can preserve size and mtime but change ctime.
        if (fault_is("image-change")) status->st_ctim.tv_sec += image_stats;
        if (image_stats > 1 && (fault_is("image-ctime-only") || fault_is("image-change-bytes")))
            ++status->st_ctim.tv_sec;
    }
    return result;
}

static int probe_close(int fd) {
    int result = close(fd);
    if (fd == digest_fd && fault_is("close")) {
        errno = EIO;
        return -1;
    }
    return result;
}

struct evp_md_ctx_st;
static int (*update_digest)(struct evp_md_ctx_st *, const void *, size_t);
static int (*finish_digest)(struct evp_md_ctx_st *, unsigned char *, unsigned int *);

static int probe_digest_update(struct evp_md_ctx_st *context, const void *data, size_t size) {
    if (fault_is("image-provider-error")) {
        provider_failed = 1;
        return 0;
    }
    return update_digest(context, data, size);
}

static int probe_digest_finish(struct evp_md_ctx_st *context, unsigned char *output, unsigned int *size) {
    int result = finish_digest(context, output, size);
    provider_finished = result == 1;
    return result;
}

static void *probe_dlopen(const char *name, int flags) {
    return fault_is("image-no-provider") ? NULL : dlopen(name, flags);
}

static void *probe_dlsym(void *library, const char *name) {
    void *symbol = dlsym(library, name);
    if (!symbol) return NULL;
    if (strcmp(name, "EVP_DigestUpdate") == 0) {
        update_digest = symbol;
        return probe_digest_update;
    }
    if (strcmp(name, "EVP_DigestFinal_ex") == 0) {
        finish_digest = symbol;
        return probe_digest_finish;
    }
    return symbol;
}

#define open probe_open
#define read probe_read
#define fstat probe_fstat
#define close probe_close
#define dlopen probe_dlopen
#define dlsym probe_dlsym
#include "payload_path.c"
#undef open
#undef read
#undef fstat
#undef close
#undef dlopen
#undef dlsym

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
    if (length >= sizeof(image_path)) return 16;
    memcpy(image_path, path, length);
    uint8_t digest[65] = {0};
    struct timespec start, end;
    if (clock_gettime(CLOCK_MONOTONIC, &start) != 0) return 17;
    int ok = zdev_running_image_hash(digest);
    if (clock_gettime(CLOCK_MONOTONIC, &end) != 0 || opens != 1) return 17;
    if (!ok) {
        for (size_t i = 0; i < sizeof(digest); ++i) if (digest[i]) return 19;
    }
    uint64_t elapsed = (uint64_t)((end.tv_sec - start.tv_sec) * INT64_C(1000000000) + end.tv_nsec - start.tv_nsec);
    const char *backend = provider_finished ? "openssl" : provider_failed ? "portable after error" : "portable";
    return printf("%s\n%s\n%" PRIu64 "\n%u\n",
                  ok ? (const char *)digest : "unavailable", backend, elapsed, image_stats) < 0 ? 20 : 0;
}
