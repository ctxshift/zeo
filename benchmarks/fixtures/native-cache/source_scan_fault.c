#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static FILE *fault_open(const char *path, const char *mode, const char *symbol) {
    const char *target = getenv("ZEO_SOURCE_SCAN_PATH");
    const char *parent = getenv("ZEO_SOURCE_SCAN_PARENT");
    const char *marker = getenv("ZEO_SOURCE_SCAN_MARKER");
    if (target && parent && marker && mode[0] == 'r' &&
        (long)getppid() == strtol(parent, NULL, 10) && strcmp(path, target) == 0) {
        // Only one read fails. A later digest or compile can still open the source.
        int witness = open(marker, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600);
        if (witness >= 0) {
            close(witness);
            errno = EIO;
            return NULL;
        }
    }
    FILE *(*original)(const char *, const char *) = dlsym(RTLD_NEXT, symbol);
    if (!original) {
        errno = EIO;
        return NULL;
    }
    return original(path, mode);
}

FILE *fopen(const char *path, const char *mode) {
    return fault_open(path, mode, "fopen");
}

FILE *fopen64(const char *path, const char *mode) {
    return fault_open(path, mode, "fopen64");
}
