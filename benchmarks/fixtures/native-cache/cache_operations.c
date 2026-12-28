#include "payload_path.c"

uint64_t probe_tick(void) {
    LARGE_INTEGER tick;
    QueryPerformanceCounter(&tick);
    return tick.QuadPart;
}

void probe_report(uint8_t *name, uint64_t start, uintptr_t bytes, uintptr_t operations) {
    LARGE_INTEGER frequency;
    QueryPerformanceFrequency(&frequency);
    printf("%s %.9f %zu %zu\n", (const char *)name,
           (double)(probe_tick() - start) / frequency.QuadPart, (size_t)bytes, (size_t)operations);
}

static void report_io(const char *name, uint64_t start, size_t bytes, size_t operations) {
    probe_report((uint8_t *)name, start, bytes, operations);
}

static HANDLE open_batch(void) {
    return CreateFileW(L"batch.i", GENERIC_READ, FILE_SHARE_READ, NULL,
                       OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
}

int32_t probe_file_operations(uint8_t *buffer, uintptr_t size, uint8_t *expected) {
    uint64_t start = probe_tick();
    for (int i = 0; i < 100; ++i) {
        HANDLE file = open_batch();
        if (file == INVALID_HANDLE_VALUE || !CloseHandle(file)) return 1;
    }
    report_io("open_close", start, 0, 100);

    HANDLE file = open_batch();
    if (file == INVALID_HANDLE_VALUE) return 2;
    DWORD count;
    start = probe_tick();
    if (!ReadFile(file, buffer, (DWORD)size, &count, NULL) || count != size) {
        CloseHandle(file);
        return 3;
    }
    report_io("read", start, count, 1);
    uint8_t digest[64] = {0};
    start = probe_tick();
    const int hashed = hash_preprocess_stdout(file, digest);
    // The producer reads 64 KiB chunks plus one EOF read on this regular file.
    report_io("producer_read_sha", start, size, (size + 65535) / 65536 + 1);
    if (!CloseHandle(file) || !hashed || memcmp(digest, expected, sizeof(digest))) return 4;

    start = probe_tick();
    if (!CopyFileW(L"batch.i", L"copy.i", TRUE)) return 5;
    report_io("copy", start, size, 1);
    start = probe_tick();
    if (!MoveFileExW(L"copy.i", L"final.i", MOVEFILE_REPLACE_EXISTING)) return 6;
    report_io("rename", start, 0, 1);
    if (!CopyFileW(L"batch.i", L"copy.i", TRUE)) return 7;
    start = probe_tick();
    if (!MoveFileExW(L"copy.i", L"final.i", MOVEFILE_REPLACE_EXISTING)) return 8;
    report_io("replace", start, 0, 1);
    start = probe_tick();
    if (!DeleteFileW(L"final.i")) return 9;
    report_io("cleanup", start, size, 1);
    return 0;
}
