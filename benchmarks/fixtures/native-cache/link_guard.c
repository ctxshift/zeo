#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>

uintptr_t zdev_msvc_link_guard_open(const uint8_t *, uintptr_t);
void zdev_msvc_link_guard_close(uintptr_t);
uint32_t zdev_msvc_link_guard_covers(uintptr_t, const uint8_t *, uintptr_t);
uint32_t zdev_msvc_link_same_file(const uint8_t *, uintptr_t, const uint8_t *, uintptr_t);

static uintptr_t open_guard(const char *roots) {
    return zdev_msvc_link_guard_open((const uint8_t *)roots, strlen(roots));
}

static int covers(uintptr_t guard, const char *path) {
    return zdev_msvc_link_guard_covers(guard, (const uint8_t *)path, strlen(path));
}

static int same_file(const char *left, const char *right) {
    return zdev_msvc_link_same_file((const uint8_t *)left, strlen(left),
                                  (const uint8_t *)right, strlen(right));
}

static DWORD handles(void) {
    DWORD count = 0;
    assert(GetProcessHandleCount(GetCurrentProcess(), &count));
    return count;
}

static char *utf8(const wchar_t *value) {
    assert(value);
    int size = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, value, -1, NULL, 0, NULL, NULL);
    assert(size > 0);
    char *result = malloc((size_t)size);
    assert(result && WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, value, -1, result, size, NULL, NULL));
    return result;
}

int wmain(int argc, wchar_t **argv) {
    assert(argc == 12 || argc == 13);
    char *sdk = utf8(_wgetenv(L"LIB"));
    LARGE_INTEGER rate;
    assert(QueryPerformanceFrequency(&rate));
    for (int i = 0; i < 5; ++i) {
        DWORD before = handles();
        LARGE_INTEGER started, stopped;
        assert(QueryPerformanceCounter(&started));
        uintptr_t guard = open_guard(sdk);
        assert(QueryPerformanceCounter(&stopped));
        assert(guard);
        printf("SDK guard %.3f ms, %lu live handles\n",
               (stopped.QuadPart - started.QuadPart) * 1000.0 / rate.QuadPart,
               (unsigned long)(handles() - before));
        zdev_msvc_link_guard_close(guard);
        assert(handles() == before);
    }
    if (argc == 13) {
        uintptr_t guard = open_guard(sdk);
        assert(guard);
        FILE *transcript = NULL;
        char line[4096];
        size_t covered = 0;
        assert(_wfopen_s(&transcript, argv[12], L"rb") == 0);
        while (fgets(line, sizeof(line), transcript)) {
            char *start = line + strspn(line, " \t");
            if (strncmp(start, "Searching ", 10) != 0) continue;
            char *path = start + 10;
            if (!path[0] || path[1] != ':') continue;
            char *colon = strrchr(path, ':');
            assert(colon > path + 1);
            *colon = '\0';
            assert(covers(guard, path));
            ++covered;
        }
        assert(!ferror(transcript) && fclose(transcript) == 0 && covered > 0);
        printf("Guard covers all %zu absolute searches in the retained transcript\n", covered);
        zdev_msvc_link_guard_close(guard);
    }
    free(sdk);

    const DWORD initial = handles();
    char *roots = utf8(argv[1]);
    char *original = utf8(argv[2]);
    char *new_shadow = utf8(argv[3]);
    char *alias = utf8(argv[5]);
    char *unlisted = utf8(argv[6]);
    char *alias_root = utf8(argv[7]);
    uintptr_t first = open_guard(roots);
    uintptr_t second = open_guard(roots);
    assert(first && second && covers(first, original) && covers(second, original));
    printf("Two simultaneous tiny-fixture guards held %lu handles\n", (unsigned long)(handles() - initial));
    HANDLE mutate = CreateFileW(argv[2], GENERIC_WRITE, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    assert(mutate == INVALID_HANDLE_VALUE && GetLastError() == ERROR_SHARING_VIOLATION);
    assert(!MoveFileExW(argv[4], argv[2], MOVEFILE_REPLACE_EXISTING));
    assert(!MoveFileExW(argv[10], argv[11], MOVEFILE_REPLACE_EXISTING));
    const DWORD publication_error = GetLastError();
    printf("Guarded output directory rename failed with Win32 error %lu\n", (unsigned long)publication_error);
    fflush(stdout);
    assert(publication_error == ERROR_SHARING_VIOLATION);
    FILE *shadow = NULL;
    assert(_wfopen_s(&shadow, argv[3], L"wb") == 0);
    assert(fputs("selected input", shadow) >= 0 && fclose(shadow) == 0);
    assert(same_file(original, original));
    assert(!same_file(new_shadow, original));
    assert(!same_file(alias, original));
    assert(!open_guard(alias_root));
    assert(!covers(first, new_shadow));
    assert(!covers(first, alias));
    assert(!covers(first, unlisted));
    zdev_msvc_link_guard_close(first);
    mutate = CreateFileW(argv[2], GENERIC_WRITE, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    assert(mutate == INVALID_HANDLE_VALUE && GetLastError() == ERROR_SHARING_VIOLATION);
    zdev_msvc_link_guard_close(second);
    assert(handles() == initial);
    assert(MoveFileExW(argv[10], argv[11], MOVEFILE_REPLACE_EXISTING));
    assert(MoveFileExW(argv[4], argv[2], MOVEFILE_REPLACE_EXISTING));
    uintptr_t shadowed = open_guard(roots);
    assert(shadowed && covers(shadowed, new_shadow) && !covers(shadowed, original));
    zdev_msvc_link_guard_close(shadowed);
    if (*argv[8]) {
        assert(CompareStringOrdinal(argv[8], -1, argv[9], -1, TRUE) == CSTR_EQUAL);
        char *case_selected = utf8(argv[8]);
        char *case_shadow = utf8(argv[9]);
        assert(same_file(case_selected, case_selected));
        assert(!same_file(case_shadow, case_selected));
        free(case_selected);
        free(case_shadow);
        puts("Case-distinct SDK file identities passed");
    }
    assert(handles() == initial);
    free(roots);
    free(original);
    free(new_shadow);
    free(alias);
    free(unlisted);
    free(alias_root);
    puts("Mutation denial, file identity, shadow selection, uncovered input, junction rejection and concurrent cleanup passed");
    return 0;
}
