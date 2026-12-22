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

int wmain(int argc, wchar_t **argv) {
    if (argc != 2) return 2;
    if (wcscmp(argv[1], L"server") == 0) {
        Sleep(2500);
        return 0;
    }
    if (wcscmp(argv[1], L"delayed") == 0) {
        Sleep(400);
        return launch(L"marker.exe", L"marker") ? 0 : 3;
    }
    if (wcscmp(argv[1], L"marker") == 0) {
        FILE *witness = NULL;
        if (fopen_s(&witness, "ordinary-child-ran.txt", "w") != 0) return 4;
        return fclose(witness) == 0 ? 0 : 5;
    }
    if (wcscmp(argv[1], L"mixed") == 0) {
        if (!launch(L"mspdbsrv.exe", L"server") || !launch(L"ordinary.exe", L"delayed")) return 6;
        return 37;
    }
    return 7;
}
