#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

ssize_t read(int fd, void *data, size_t length) {
    ssize_t (*original)(int, void *, size_t) = dlsym(RTLD_NEXT, "read");
    if (!original) {
        errno = EIO;
        return -1;
    }
    ssize_t count = original(fd, data, length);
    const char *image = getenv("ZEO_TEST_RUNNING_IMAGE");
    const char *replacement = getenv("ZEO_TEST_REPLACEMENT_IMAGE");
    if (count <= 0 || !image || !replacement) return count;

    int saved_errno = errno;
    char descriptor[64], path[PATH_MAX];
    snprintf(descriptor, sizeof(descriptor), "/proc/self/fd/%d", fd);
    ssize_t size = readlink(descriptor, path, sizeof(path) - 1);
    if (size >= 0) {
        path[size] = 0;
        if (strcmp(path, image) == 0 && rename(replacement, image) != 0) return -1;
    }
    errno = saved_errno;
    return count;
}
