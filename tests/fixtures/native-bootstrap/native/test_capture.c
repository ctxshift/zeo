
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <windows.h>

static volatile LONG fail_next_read;

static BOOL WINAPI capture_read(HANDLE handle, LPVOID data, DWORD size, LPDWORD count, LPOVERLAPPED overlap) {
    if (InterlockedExchange(&fail_next_read, 0)) {
        SetLastError(ERROR_READ_FAULT);
        return FALSE;
    }
    return ReadFile(handle, data, size, count, overlap);
}

#define ReadFile capture_read
#include "payload_path.c"
#undef ReadFile

static void leave_marker(const char *name) {
    FILE *marker = fopen(name, "wb");
    if (marker) fclose(marker);
}

static BOOL await_marker(const char *name, DWORD timeout_ms) {
    const ULONGLONG deadline = GetTickCount64() + timeout_ms;
    do {
        if (GetFileAttributesA(name) != INVALID_FILE_ATTRIBUTES) return TRUE;
        Sleep(10);
    } while (GetTickCount64() < deadline);
    return FALSE;
}

static DWORD WINAPI blocked_writer(LPVOID context) {
    (void)context;
    Sleep(1500);
    leave_marker("writer-timed-out");
    ExitProcess(17);
}

static int emit_large_output(void) {
    HANDLE thread = CreateThread(NULL, 0, blocked_writer, NULL, 0, NULL);
    if (!thread) return 7;
    CloseHandle(thread);
    static char bytes[4 * 65536];
    DWORD count;
    memset(bytes, 'X', sizeof(bytes));
    if (!WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), bytes, sizeof(bytes), &count, NULL)) return 8;
    memset(bytes, 'Y', sizeof(bytes));
    if (!WriteFile(GetStdHandle(STD_ERROR_HANDLE), bytes, sizeof(bytes), &count, NULL)) return 9;
    return 0;
}

static int start_descendant(void) {
    wchar_t executable[PATH_CAPACITY];
    const DWORD length = GetModuleFileNameW(NULL, executable, PATH_CAPACITY);
    if (!length || length == PATH_CAPACITY) return 10;
    wchar_t command[] = L"test_capture.exe descendant";
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    PROCESS_INFORMATION child;
    if (!CreateProcessW(executable, command, NULL, NULL, TRUE, CREATE_NO_WINDOW, NULL, NULL, &startup, &child)) return 11;
    CloseHandle(child.hThread);
    CloseHandle(child.hProcess);
    if (!await_marker("descendant-ready", 5000)) return 12;
    puts("parent tail");
    return 23;
}

static int hold_pipes(void) {
    leave_marker("descendant-ready");
    if (!await_marker("release-descendant", 5000)) puts("descendant held the pipe");
    leave_marker("descendant-finished");
    return 0;
}

int main(int argc, char **argv) {
    if (argc == 2) {
        if (strcmp(argv[1], "output") == 0) return emit_large_output();
        if (strcmp(argv[1], "inherit") == 0) return start_descendant();
        if (strcmp(argv[1], "descendant") == 0) return hold_pipes();
        return 13;
    }
    static uint8_t out[65536], err[65536];
    uint8_t output[] = "test_capture.exe\0.\0\0\0output";
    NativeTestOutcome result = zdev_run_test_case(output, sizeof(output), out, err, sizeof(out));
    if (result.kind != PROCESS_EXITED || result.code != 0 ||
        result.stdout_size != sizeof(out) || result.stderr_size != sizeof(err) ||
        result.stdout_truncated != 1 || result.stderr_truncated != 1 ||
        out[0] != 'X' || out[sizeof(out) - 1] != 'X' ||
        err[0] != 'Y' || err[sizeof(err) - 1] != 'Y') return 20;

    uint64_t cpu_ns = UINT64_MAX;
    result = zdev_run_toolchain_probe(output, sizeof(output), out, err, sizeof(out), (uint8_t *)&cpu_ns);
    if (result.kind != PROCESS_EXITED || result.code != 0 || cpu_ns == UINT64_MAX) return 25;

    InterlockedExchange(&fail_next_read, 1);
    result = zdev_run_test_case(output, sizeof(output), out, err, sizeof(out));
    if (result.kind != PROCESS_FAILED || GetFileAttributesA("writer-timed-out") != INVALID_FILE_ATTRIBUTES) return 21;

    uint8_t inherit[] = "test_capture.exe\0.\0\0\0inherit";
    result = zdev_run_test_case(inherit, sizeof(inherit), out, err, sizeof(out));
    leave_marker("release-descendant");
    if (!await_marker("descendant-finished", 5000)) return 22;
    static const char expected[] = "parent tail\r\n";
    if (result.kind != PROCESS_EXITED || result.code != 23 ||
        result.stdout_size != sizeof(expected) - 1 || result.stderr_size != 0 ||
        memcmp(out, expected, sizeof(expected) - 1) != 0) return 24;
    puts("capture drains, handles read failure, and finishes while descendants hold the pipes");
    return 0;
}
