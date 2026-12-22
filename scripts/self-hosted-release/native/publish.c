#if defined(__linux__)
#define _GNU_SOURCE
#elif defined(__APPLE__)
#define _DARWIN_C_SOURCE
#endif

#include <stdio.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

int wmain(int argc, wchar_t **argv) {
    if (argc != 3) return 2;
    if (MoveFileExW(argv[1], argv[2], 0)) return 0;
    fprintf(stderr, "Could not publish installation (Windows error %lu)\n", GetLastError());
    return 1;
}
#else
#include <fcntl.h>

int main(int argc, char **argv) {
    if (argc != 3) return 2;
#if defined(__APPLE__)
    if (renamex_np(argv[1], argv[2], RENAME_EXCL) == 0) return 0;
#else
    if (renameat2(AT_FDCWD, argv[1], AT_FDCWD, argv[2], RENAME_NOREPLACE) == 0) return 0;
#endif
    perror("Could not publish installation");
    return 1;
}
#endif
