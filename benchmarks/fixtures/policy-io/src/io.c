#define WASI(name) __attribute__((import_module("wasi_snapshot_preview1"), import_name(name)))
typedef unsigned int u32;
typedef unsigned long long u64;
struct iovec { unsigned char *base; u32 length; };
WASI("path_open") extern int open_at(u32, u32, const char *, u32, u32, u64, u64, u32, u32 *);
WASI("fd_read") extern int read_fd(u32, const struct iovec *, u32, u32 *);
WASI("fd_close") extern int close_fd(u32);

static unsigned char buffer[16384];

int read_batch(int large) {
    int total = 0;
    for (int i = 0; i < (large ? 1 : 128); ++i) {
        char path[] = "s000";
        path[1] += i / 100;
        path[2] += (i / 10) % 10;
        path[3] += i % 10;
        u32 fd;
        if (open_at(3, 0, large ? "bulk" : path, 4, 0, 2, 0, 0, &fd)) return -1;
        struct iovec chunk = {buffer, sizeof(buffer)};
        u32 count;
        do {
            if (read_fd(fd, &chunk, 1, &count)) return -2;
            total += (int)count;
        } while (count);
        if (close_fd(fd)) return -3;
    }
    return total;
}
