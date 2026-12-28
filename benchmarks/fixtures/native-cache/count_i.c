#include <stdio.h>
#include <wchar.h>
#include <windows.h>

static unsigned long long size_of(const WIN32_FIND_DATAW *data) {
    return ((unsigned long long)data->nFileSizeHigh << 32) | data->nFileSizeLow;
}

int zdev_test_count_preprocessed_files(int argc, wchar_t **argv, const wchar_t *log) {
    const wchar_t *target = NULL;
    int preprocess = 0;
    int stdout_preprocess = 0;
    unsigned stdout_units = 0;
    for (int i = 1; i < argc; ++i) {
        if (wcscmp(argv[i], L"/P") == 0) preprocess = 1;
        if (wcscmp(argv[i], L"/EP") == 0) stdout_preprocess = 1;
        if (wcsncmp(argv[i], L"/Fi", 3) == 0) target = argv[i] + 3;
        if (wcsncmp(argv[i], L"/Tc", 3) == 0 || wcsncmp(argv[i], L"/Tp", 3) == 0) ++stdout_units;
    }
    if (!preprocess && !stdout_preprocess) return 1;
    unsigned long long bytes = 0;
    unsigned units = 0;
    if (!preprocess) {
        LARGE_INTEGER size;
        if (!GetFileSizeEx(GetStdHandle(STD_OUTPUT_HANDLE), &size) || size.QuadPart < 0) return 0;
        bytes = (unsigned long long)size.QuadPart;
        units = stdout_units;
    } else {
        if (!target || !*target) return 0;
        size_t length = wcslen(target);
        wchar_t filter[1024];
        int batch = target[length - 1] == L'/' || target[length - 1] == L'\\';
        if (swprintf(filter, sizeof(filter) / sizeof(*filter), L"%ls%ls", target, batch ? L"*.i" : L"") < 0) return 0;
        WIN32_FIND_DATAW data;
        HANDLE search = FindFirstFileW(filter, &data);
        if (search == INVALID_HANDLE_VALUE) return 0;
        do {
            bytes += size_of(&data);
            ++units;
        } while (FindNextFileW(search, &data));
        const DWORD end = GetLastError();
        FindClose(search);
        if (end != ERROR_NO_MORE_FILES) return 0;
    }
    FILE *file = NULL;
    if (_wfopen_s(&file, log, L"ab") != 0) return 0;
    int written = fprintf(file, "%u %llu\n", units, bytes);
    return fclose(file) == 0 && written > 0;
}
