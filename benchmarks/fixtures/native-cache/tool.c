#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>

static int write_header(const wchar_t *path, int value) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"wb") != 0) return 0;
    int written = fprintf(file, "#define NESTED %d\n", value);
    return fclose(file) == 0 && written > 0;
}

static int mark_backend(const wchar_t *path) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"ab") != 0) return 0;
    int written = fputc('B', file);
    return fclose(file) == 0 && written == 'B';
}

static int replace_left(const wchar_t *path, wchar_t *backup, size_t capacity) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"rb") != 0) return -1;
    char data[4096];
    size_t size = fread(data, 1, sizeof(data) - 1, file);
    if (fclose(file) != 0) return -1;
    data[size] = '\0';
    if (!strstr(data, "int left(void)")) return 0;
    if (swprintf(backup, capacity, L"%ls.backend-original", path) < 0 || !CopyFileW(path, backup, TRUE)) return -1;
    if (_wfopen_s(&file, path, L"wb") != 0) return -1;
    int written = fputs("int left(void) { return 99; }\n", file);
    return fclose(file) == 0 && written >= 0 ? 1 : -1;
}

static int run_real(const wchar_t *path) {
    const wchar_t *rest = GetCommandLineW();
    if (*rest == L'"') {
        ++rest;
        while (*rest && *rest != L'"') ++rest;
        if (*rest) ++rest;
    } else {
        while (*rest && *rest != L' ' && *rest != L'\t') ++rest;
    }
    size_t size = wcslen(path) + wcslen(rest) + 3;
    wchar_t *command = calloc(size, sizeof(*command));
    if (!command) return 125;
    swprintf(command, size, L"\"%ls\"%ls", path, rest);
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    PROCESS_INFORMATION child = {0};
    BOOL created = CreateProcessW(path, command, NULL, NULL, TRUE, 0, NULL, NULL, &startup, &child);
    free(command);
    if (!created) return 125;
    DWORD status = 125;
    WaitForSingleObject(child.hProcess, INFINITE);
    GetExitCodeProcess(child.hProcess, &status);
    CloseHandle(child.hThread);
    CloseHandle(child.hProcess);
    return (int)status;
}

int wmain(int argc, wchar_t **argv) {
    if (argc == 3 && wcscmp(argv[1], L"--lock") == 0) {
        HANDLE file = CreateFileW(argv[2], GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        if (file == INVALID_HANDLE_VALUE) return 125;
        puts("locked");
        fflush(stdout);
        getchar();
        CloseHandle(file);
        return 0;
    }
    const wchar_t *program = wcsrchr(argv[0], L'\\');
    const wchar_t *slash = wcsrchr(argv[0], L'/');
    if (slash && (!program || slash > program)) program = slash;
    program = program ? program + 1 : argv[0];
    const int linking = _wcsicmp(program, L"link.exe") == 0;
    const wchar_t *real = _wgetenv(linking ? L"ZEO_TEST_REAL_LINK" : L"ZEO_TEST_REAL_CL");
    if (!real) return 125;
    const wchar_t *mode = _wgetenv(L"ZEO_TEST_MUTATION");
    if (!mode) return run_real(real);
    const wchar_t *header = _wgetenv(L"ZEO_TEST_HEADER");
    int preprocess = 0, compile = 0, left_source = 0, cpp_source = 0, live_replay = 0;
    const wchar_t *compile_input = NULL;
    for (int i = 1; i < argc; ++i) {
        if (wcscmp(argv[i], L"/P") == 0) preprocess = 1;
        if (wcscmp(argv[i], L"/c") == 0) compile = 1;
        if (wcscmp(argv[i], L"/Fiverify.i") == 0) live_replay = 1;
        if (wcsncmp(argv[i], L"/Tp", 3) == 0 && wcsstr(argv[i], L"value.cpp")) cpp_source = 1;
        if (wcsncmp(argv[i], L"/Tc", 3) == 0) {
            compile_input = argv[i] + 3;
            if (wcsstr(compile_input, L"left_probe.c")) left_source = 1;
        }
    }
    const int restore = preprocess && left_source && wcscmp(mode, L"header-aba") == 0;
    if (restore || (linking && wcscmp(mode, L"link-edit") == 0)) {
        if (!header || !write_header(header, 21)) return 125;
    }
    if (linking && wcscmp(mode, L"link-remove") == 0 && (!header || !DeleteFileW(header))) return 125;
    int replaced = 0;
    wchar_t backup[512];
    if (compile && wcscmp(mode, L"backend-edit") == 0) {
        const wchar_t *backend = _wgetenv(L"ZEO_TEST_BACKEND");
        if (!backend || !mark_backend(backend)) return 125;
        if (compile_input) replaced = replace_left(compile_input, backup, sizeof(backup) / sizeof(*backup));
        if (replaced < 0) return 125;
    }
    const int code = run_real(real);
    if (replaced && !MoveFileExW(backup, compile_input, MOVEFILE_REPLACE_EXISTING)) return 125;
    if (restore && !write_header(header, 20)) return 125;
    if (code == 0 && preprocess && live_replay) {
        if (left_source && wcscmp(mode, L"post-replay-header-edit") == 0 && (!header || !write_header(header, 21))) return 125;
        if (cpp_source && wcscmp(mode, L"post-replay-frontend-edit") == 0) {
            const wchar_t *frontend = _wgetenv(L"ZEO_TEST_CPP_FRONTEND");
            if (!frontend || !mark_backend(frontend)) return 125;
        }
    }
    return code;
}
