/* Freestanding WASI preview1 ABI. Return a byte on success, negative errno on failure. */
#define WASI(name) __attribute__((import_module("wasi_snapshot_preview1"), import_name(name)))
typedef unsigned int u32;
typedef unsigned long long u64;
struct iovec { unsigned char *base; u32 length; };
WASI("path_open") extern int open_at(u32, u32, const char *, u32, u32, u64, u64, u32, u32 *);
WASI("fd_read") extern int read_fd(u32, const struct iovec *, u32, u32 *);
WASI("fd_close") extern int close_fd(u32);

int asset_probe(int mode) {
    const char *path = "asset";
    u32 length = 5;
    if (mode == 2) { path = "../outside"; length = 10; }
    if (mode == 3) { path = "link/asset"; length = 10; }
    u32 fd;
    /* Preopen fd 3, follow symlinks, request FD_READ or FD_WRITE. */
    int err = open_at(3, 1, path, length, mode == 4 ? 8 : 0,
                      mode == 1 ? 64 : 2, 0, 0, &fd);
    if (err) return -err;
    unsigned char byte = 0;
    struct iovec buf = { &byte, 1 };
    u32 count = 0;
    if (mode != 1) err = read_fd(fd, &buf, 1, &count);
    close_fd(fd);
    return err ? -err : (int)byte;
}
