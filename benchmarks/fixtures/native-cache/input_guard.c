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
uint32_t zdev_msvc_enable_generated_observations(uintptr_t);
uint32_t zdev_msvc_watch_directory(uintptr_t, const uint8_t *, uintptr_t);
uint32_t zdev_msvc_observe_generated_input(uintptr_t, const uint8_t *, uintptr_t);
uint32_t zdev_msvc_generated_inputs_observable(uintptr_t);
uint32_t zdev_msvc_check_observations(uintptr_t, const uint8_t *, uintptr_t);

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

static int generated_shadow(wchar_t **args) {
    const int direct = !wcscmp(args[0], L"direct");
    const uintptr_t guard = zdev_msvc_input_guard_open();
    uint8_t path[4096], stage[4096];
    const uintptr_t stage_length = spelling(args[1], stage, sizeof(stage));
    assert(guard && zdev_msvc_enable_generated_observations(guard));
    for (int i = 1; i <= 3; ++i) {
        const uintptr_t length = spelling(args[i], path, sizeof(path));
        assert(zdev_msvc_watch_directory(guard, path, length));
    }
    for (int i = 5; i <= 8; ++i) {
        const uintptr_t length = spelling(args[i], path, sizeof(path));
        assert(zdev_msvc_observe_generated_input(guard, path, length));
    }
    const int admitted = zdev_msvc_generated_inputs_observable(guard);
    write_snapshot(args[4], "#define VALUE 2\n");
    const int stable = zdev_msvc_check_observations(guard, stage, stage_length);
    zdev_msvc_input_guard_close(guard);
    if (direct) {
        assert(admitted && !stable);
        puts("Direct shadow creation invalidated the observation");
    } else {
        if (admitted && stable) {
            fputs("Dangling shadow target appeared without invalidation\n", stderr);
            return 9;
        }
        assert(!admitted);
        puts("Dangling shadow rejected before external target creation");
    }
    return 0;
}

int wmain(int argc, wchar_t **argv) {
    if (argc == 10) return generated_shadow(argv + 1);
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
