#define UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

static int launch(const wchar_t *image, const wchar_t *mode) {
    wchar_t command[128];
    if (swprintf_s(command, 128, L"%ls %ls", image, mode) < 0) return 0;
    STARTUPINFOW startup = {0};
    PROCESS_INFORMATION process;
    startup.cb = sizeof(startup);
    if (!CreateProcessW(image, command, NULL, NULL, FALSE, DETACHED_PROCESS,
                        NULL, NULL, &startup, &process)) return 0;
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    return 1;
}

static int witness(const char *path) {
    FILE *file = NULL;
    if (fopen_s(&file, path, "w") != 0) return 4;
    return fclose(file) == 0 ? 0 : 5;
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 2) return 2;
    if (wcscmp(argv[1], L"server") == 0) {
        Sleep(8000);
        return witness("compiler-server-expired.txt");
    }
    if (wcscmp(argv[1], L"delayed") == 0) {
        Sleep(400);
        return launch(L"marker.exe", L"marker") ? 0 : 3;
    }
    if (wcscmp(argv[1], L"marker") == 0) {
        return witness("ordinary-child-ran.txt");
    }
    if (wcscmp(argv[1], L"mixed") == 0 && !launch(L"mspdbsrv.exe", L"server")) return 6;
    if (wcscmp(argv[1], L"mixed") == 0 || wcscmp(argv[1], L"ordinary") == 0) {
        return launch(L"ordinary.exe", L"delayed") ? 37 : 7;
    }
    return 7;
}
