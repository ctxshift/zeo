#define UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

static int launch(const wchar_t *image, const wchar_t *mode, DWORD flags) {
    wchar_t command[128];
    if (swprintf_s(command, 128, L"%ls %ls", image, mode) < 0) return 0;
    STARTUPINFOW startup = {0};
    PROCESS_INFORMATION process;
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESHOWWINDOW;
    startup.wShowWindow = SW_HIDE;
    if (!CreateProcessW(image, command, NULL, NULL, FALSE, flags,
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
    if (wcscmp(argv[1], L"server-console") == 0) {
        if (!GetConsoleWindow() || witness("compiler-server-console.txt") != 0) return 8;
    }
    if (wcscmp(argv[1], L"server") == 0 || wcscmp(argv[1], L"server-console") == 0) {
        Sleep(8000);
        return witness("compiler-server-expired.txt");
    }
    if (wcscmp(argv[1], L"delayed") == 0) {
        Sleep(400);
        return launch(L"marker.exe", L"marker", DETACHED_PROCESS) ? 0 : 3;
    }
    if (wcscmp(argv[1], L"marker") == 0) {
        return witness("ordinary-child-ran.txt");
    }
    if (wcscmp(argv[1], L"mixed") == 0 &&
        !launch(L"mspdbsrv.exe", L"server", DETACHED_PROCESS)) return 6;
    if (wcscmp(argv[1], L"console") == 0) {
        if (!launch(L"mspdbsrv.exe", L"server-console", CREATE_NEW_CONSOLE)) return 6;
        ULONGLONG deadline = GetTickCount64() + 5000;
        while (GetFileAttributesW(L"compiler-server-console.txt") == INVALID_FILE_ATTRIBUTES) {
            if (GetTickCount64() >= deadline) return 8;
            Sleep(10);
        }
    }
    if (wcscmp(argv[1], L"mixed") == 0 || wcscmp(argv[1], L"ordinary") == 0 ||
        wcscmp(argv[1], L"console") == 0) {
        return launch(L"ordinary.exe", L"delayed", DETACHED_PROCESS) ? 37 : 7;
    }
    return 7;
}
