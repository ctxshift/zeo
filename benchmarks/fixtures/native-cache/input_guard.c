#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>

uintptr_t zdev_msvc_input_guard_open(void);
void zdev_msvc_input_guard_close(uintptr_t);
uint32_t zdev_msvc_verify_snapshot(uintptr_t, const uint8_t *, uintptr_t, const uint8_t *);
uint32_t zdev_proof_file_hash(const uint8_t *, uintptr_t, uint8_t *, uint32_t);

static void write_snapshot(const wchar_t *path, const char *text) {
    FILE *file = NULL;
    assert(!_wfopen_s(&file, path, L"wb"));
    assert(fputs(text, file) >= 0);
    assert(!fclose(file));
}

static int spelling(const wchar_t *path, uint8_t *name, int capacity) {
    int units = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, path, -1, (char *)name, capacity, NULL, NULL);
    assert(units > 1);
    return units - 1;
}

int wmain(int argc, wchar_t **argv) {
    assert(argc == 3);
    uint8_t physical[4096], junction[4096], expected[64];
    const uintptr_t physical_size = spelling(argv[1], physical, sizeof(physical));
    const uintptr_t junction_size = spelling(argv[2], junction, sizeof(junction));
    write_snapshot(argv[1], "#define ANSWER 42\n");
    assert(zdev_proof_file_hash(physical, physical_size, expected, 0) == 1);
    write_snapshot(argv[1], "#define ANSWER 43\n");
    uintptr_t guard = zdev_msvc_input_guard_open();
    assert(guard && !zdev_msvc_verify_snapshot(guard, junction, junction_size, expected));
    zdev_msvc_input_guard_close(guard);

    write_snapshot(argv[1], "#define ANSWER 42\n");
    guard = zdev_msvc_input_guard_open();
    assert(guard && zdev_msvc_verify_snapshot(guard, junction, junction_size, expected));
    HANDLE writer = CreateFileW(argv[1], GENERIC_WRITE, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    assert(writer == INVALID_HANDLE_VALUE && GetLastError() == ERROR_SHARING_VIOLATION);
    zdev_msvc_input_guard_close(guard);
    write_snapshot(argv[1], "#define ANSWER 43\n");
    puts("Snapshot edits rejected before and after guard acquisition");
    return 0;
}
