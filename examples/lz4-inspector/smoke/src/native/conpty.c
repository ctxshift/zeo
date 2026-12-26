#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include "conpty.h"

#pragma comment(lib, "shell32.lib")

enum { timeout_ms = 10000, columns = 100, rows = 30, key_capacity = 3 };
static const wchar_t inspector[] = L"lz4-inspector.exe";
static const wchar_t repeat_file[] = L"repeat.txt";
static const wchar_t random_file[] = L"random data.bin";
static const wchar_t empty_file[] = L"empty.bin";
static const wchar_t capture_file[] = L"capture.log";
static const wchar_t file_arguments[] = L"repeat.txt \"random data.bin\" empty.bin missing.bin";

struct session {
    wchar_t directory[MAX_PATH];
    wchar_t executable[MAX_PATH];
    wchar_t environment[2 * MAX_PATH + 32];
    HPCON terminal;
    HANDLE input;
    HANDLE output;
    HANDLE process;
    char pending[16384];
    size_t pending_length;
};

static int path_in(const struct session *session, wchar_t path[MAX_PATH], const wchar_t *name) {
    return swprintf(path, MAX_PATH, L"%ls\\%ls", session->directory, name) >= 0;
}

static void close_handle(HANDLE handle) {
    if (handle && handle != INVALID_HANDLE_VALUE) CloseHandle(handle);
}

static void close_process(HANDLE process) {
    if (!process) return;
    if (WaitForSingleObject(process, 0) == WAIT_TIMEOUT) {
        TerminateProcess(process, 1);
        WaitForSingleObject(process, timeout_ms);
    }
    CloseHandle(process);
}

static DWORD remove_tree(const wchar_t *path) {
    DWORD attributes = GetFileAttributesW(path);
    if (attributes == INVALID_FILE_ATTRIBUTES) return GetLastError();
    // Remove junctions and symlinks themselves without opening their targets.
    if (!(attributes & FILE_ATTRIBUTE_REPARSE_POINT) && (attributes & FILE_ATTRIBUTE_READONLY) &&
        !SetFileAttributesW(path, attributes & ~FILE_ATTRIBUTE_READONLY)) return GetLastError();
    if (!(attributes & FILE_ATTRIBUTE_DIRECTORY)) return DeleteFileW(path) ? ERROR_SUCCESS : GetLastError();
    if (attributes & FILE_ATTRIBUTE_REPARSE_POINT) return RemoveDirectoryW(path) ? ERROR_SUCCESS : GetLastError();

    WIN32_FIND_DATAW entry;
    size_t length = wcslen(path);
    wchar_t *child = malloc((length + 1 + MAX_PATH) * sizeof(*child));
    if (!child) return ERROR_OUTOFMEMORY;
    wcscpy(child, path);
    wcscpy(child + length, L"\\*");
    HANDLE find = FindFirstFileW(child, &entry);
    DWORD error = ERROR_SUCCESS;
    if (find == INVALID_HANDLE_VALUE) {
        DWORD code = GetLastError();
        if (code != ERROR_FILE_NOT_FOUND) error = code;
    } else {
        do {
            if (wcscmp(entry.cFileName, L".") == 0 || wcscmp(entry.cFileName, L"..") == 0) continue;
            wcscpy(child + length + 1, entry.cFileName);
            DWORD code = remove_tree(child);
            if (error == ERROR_SUCCESS) error = code;
        } while (FindNextFileW(find, &entry));
        DWORD code = GetLastError();
        if (error == ERROR_SUCCESS && code != ERROR_NO_MORE_FILES) error = code;
        FindClose(find);
    }
    free(child);
    if (!RemoveDirectoryW(path) && error == ERROR_SUCCESS) error = GetLastError();
    return error;
}

static DWORD cleanup_directory(const wchar_t *directory) {
    // Use extended-length paths so children can create deeper trees than MAX_PATH.
    wchar_t path[MAX_PATH + 8];
    if (wcsncmp(directory, L"\\\\?\\", 4) == 0) return remove_tree(directory);
    if (wcsncmp(directory, L"\\\\", 2) == 0) {
        swprintf(path, MAX_PATH + 8, L"\\\\?\\UNC\\%ls", directory + 2);
    } else {
        swprintf(path, MAX_PATH + 8, L"\\\\?\\%ls", directory);
    }
    return remove_tree(path);
}

int smoke_close(void *opaque) {
    struct session *session = opaque;
    close_process(session->process);
    close_handle(session->input);
    // Close the output reader before teardown so ConPTY cannot block on its final frame.
    close_handle(session->output);
    if (session->terminal) ClosePseudoConsole(session->terminal);
    DWORD error = session->directory[0] ? cleanup_directory(session->directory) : ERROR_SUCCESS;
    if (error != ERROR_SUCCESS) {
        fwprintf(stderr, L"Could not remove smoke directory %ls (Win32 error %lu)\n",
                 session->directory, error);
    }
    free(session);
    return error == ERROR_SUCCESS;
}

static int make_directory(struct session *session) {
    wchar_t temp[MAX_PATH];
    DWORD length = GetTempPathW(MAX_PATH, temp);
    if (!length || length >= MAX_PATH) return 0;
    ULONGLONG tick = GetTickCount64();
    for (unsigned attempt = 0; attempt < 32; ++attempt) {
        wchar_t path[MAX_PATH];
        int size = swprintf(path, MAX_PATH, L"%lslz4-inspector-%lu-%llu-%u",
                            temp, GetCurrentProcessId(), tick, attempt);
        if (size < 0 || size + 1 + (int)wcslen(inspector) >= MAX_PATH) return 0;
        if (CreateDirectoryW(path, NULL)) {
            wcscpy(session->directory, path);
            return 1;
        }
        if (GetLastError() != ERROR_ALREADY_EXISTS) return 0;
    }
    return 0;
}

static int make_environment(struct session *session) {
    wchar_t windows[MAX_PATH];
    UINT length = GetWindowsDirectoryW(windows, MAX_PATH);
    if (!length || length >= MAX_PATH) return 0;
    size_t capacity = sizeof(session->environment) / sizeof(session->environment[0]);
    int path = swprintf(session->environment, capacity, L"Path=%ls\\System32", windows);
    return path >= 0 && swprintf(session->environment + path + 1, capacity - path - 1,
                                L"SystemRoot=%ls", windows) >= 0;
}

static int write_fixture(const struct session *session, const wchar_t *name, const void *bytes, size_t size) {
    wchar_t path[MAX_PATH];
    if (!path_in(session, path, name)) return 0;
    FILE *file = _wfopen(path, L"wb");
    if (!file) return 0;
    int written = fwrite(bytes, 1, size, file) == size;
    return fclose(file) == 0 && written;
}

static void random_fixture(unsigned char bytes[20000]) {
    // Match the former fixture: MT19937 seeded with the single integer 7.
    enum { words = 624, offset = 397, seed = 7 };
    uint32_t state[words] = {19650218};
    for (unsigned i = 1; i < words; ++i) {
        uint32_t prev = state[i - 1];
        state[i] = 1812433253u * (prev ^ (prev >> 30)) + i;
    }
    unsigned index = 1;
    for (unsigned i = 0; i < words; ++i) {
        uint32_t prev = state[index - 1];
        state[index] = (state[index] ^ ((prev ^ (prev >> 30)) * 1664525u)) + seed;
        if (++index == words) {
            state[0] = state[words - 1];
            index = 1;
        }
    }
    for (unsigned i = 1; i < words; ++i) {
        uint32_t prev = state[index - 1];
        state[index] = (state[index] ^ ((prev ^ (prev >> 30)) * 1566083941u)) - index;
        if (++index == words) {
            state[0] = state[words - 1];
            index = 1;
        }
    }
    state[0] = 0x80000000u;
    for (unsigned i = 0; i < 20000 / 4; ++i) {
        index = i % words;
        uint32_t combined = (state[index] & 0x80000000u) | (state[(index + 1) % words] & 0x7fffffffu);
        uint32_t value = state[(index + offset) % words] ^ (combined >> 1);
        if (combined & 1) value ^= 0x9908b0dfu;
        state[index] = value;
        value ^= value >> 11;
        value ^= (value << 7) & 0x9d2c5680u;
        value ^= (value << 15) & 0xefc60000u;
        value ^= value >> 18;
        for (unsigned byte = 0; byte < 4; ++byte) bytes[4 * i + byte] = (unsigned char)(value >> (8 * byte));
    }
}

static int prepare(struct session *session, const wchar_t *source) {
    if (!make_directory(session) || !make_environment(session) ||
        !path_in(session, session->executable, inspector) ||
        !CopyFileW(source, session->executable, TRUE) ||
        !SetFileAttributesW(session->executable, FILE_ATTRIBUTE_NORMAL)) return 0;

    unsigned char repeat[70000];
    unsigned char random[20000];
    memset(repeat, 'a', sizeof(repeat));
    random_fixture(random);
    return write_fixture(session, repeat_file, repeat, sizeof(repeat)) &&
           write_fixture(session, random_file, random, sizeof(random)) &&
           write_fixture(session, empty_file, "", 0);
}

static HANDLE launch(struct session *session, const wchar_t *args, STARTUPINFOW *startup, DWORD flags, BOOL inherit) {
    wchar_t command[MAX_PATH + 80];
    if (swprintf(command, MAX_PATH + 80, L"\"%ls\" %ls", session->executable, args) < 0) return NULL;
    PROCESS_INFORMATION child = {0};
    if (!CreateProcessW(session->executable, command, NULL, NULL, inherit, flags | CREATE_UNICODE_ENVIRONMENT,
                        session->environment, session->directory, startup, &child)) {
        fprintf(stderr, "CreateProcessW failed (Win32 error %lu)\n", GetLastError());
        return NULL;
    }
    CloseHandle(child.hThread);
    return child.hProcess;
}

static int expect_exit_code(HANDLE process, DWORD expected) {
    DWORD code;
    if (!GetExitCodeProcess(process, &code)) {
        fprintf(stderr, "Could not obtain child exit status (Win32 error %lu)\n", GetLastError());
        return 0;
    }
    if (code == expected) return 1;
    fprintf(stderr, "Expected exit %lu, got %lu\n", expected, code);
    return 0;
}

static int expect_exit(HANDLE process, DWORD expected) {
    if (WaitForSingleObject(process, timeout_ms) == WAIT_OBJECT_0) return expect_exit_code(process, expected);
    fputs("Could not obtain child exit status within 10 seconds\n", stderr);
    return 0;
}

static int capture_contains(HANDLE capture, const char *expected) {
    LARGE_INTEGER beginning = {0};
    if (!SetFilePointerEx(capture, beginning, NULL, FILE_BEGIN)) return 0;
    char chunk[2048];
    size_t needle_length = strlen(expected);
    if (needle_length == 0 || needle_length > sizeof(chunk)) return 0;
    size_t overlap = 0;
    DWORD read;
    while (ReadFile(capture, chunk + overlap, (DWORD)(sizeof(chunk) - overlap), &read, NULL) && read) {
        size_t length = overlap + read;
        for (size_t i = 0; i + needle_length <= length; ++i) {
            if (memcmp(chunk + i, expected, needle_length) == 0) return 1;
        }
        overlap = length < needle_length ? length : needle_length - 1;
        memmove(chunk, chunk + length - overlap, overlap);
    }
    return 0;
}

static int redirected_check(struct session *session, const wchar_t *args, DWORD code, const char *expected) {
    wchar_t path[MAX_PATH];
    if (!path_in(session, path, capture_file)) return 0;
    SECURITY_ATTRIBUTES inherit = {sizeof(inherit), NULL, TRUE};
    HANDLE input = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                               &inherit, OPEN_EXISTING, 0, NULL);
    HANDLE unused = CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                &inherit, OPEN_EXISTING, 0, NULL);
    HANDLE capture = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ,
                                 &inherit, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    int ok = 0;
    if (input != INVALID_HANDLE_VALUE && unused != INVALID_HANDLE_VALUE && capture != INVALID_HANDLE_VALUE) {
        STARTUPINFOW startup = {0};
        startup.cb = sizeof(startup);
        startup.dwFlags = STARTF_USESTDHANDLES;
        startup.hStdInput = input;
        startup.hStdOutput = code == 0 ? capture : unused;
        startup.hStdError = code == 0 ? unused : capture;
        HANDLE child = launch(session, args, &startup, CREATE_NO_WINDOW, TRUE);
        ok = child && expect_exit(child, code) && capture_contains(capture, expected);
        close_process(child);
        if (!ok) fprintf(stderr, "Expected redirected output containing %s\n", expected);
    }
    close_handle(capture);
    close_handle(unused);
    close_handle(input);
    return ok;
}

static int connect_terminal(struct session *session) {
    HANDLE reader = NULL;
    HANDLE writer = NULL;
    HRESULT result = E_FAIL;
    if (CreatePipe(&reader, &session->input, NULL, 4096) && CreatePipe(&session->output, &writer, NULL, 0)) {
        COORD size = {columns, rows};
        result = CreatePseudoConsole(size, reader, writer, 0, &session->terminal);
    }
    close_handle(reader);
    close_handle(writer);
    if (FAILED(result)) {
        fprintf(stderr, "CreatePseudoConsole failed (HRESULT 0x%08lx)\n", (unsigned long)result);
        return 0;
    }
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &size);
    STARTUPINFOEXW startup = {0};
    startup.StartupInfo.cb = sizeof(startup);
    // Null standard handles let ConPTY supply its handles even when CI redirects ours.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = malloc(size);
    if (startup.lpAttributeList && InitializeProcThreadAttributeList(startup.lpAttributeList, 1, 0, &size)) {
        if (UpdateProcThreadAttribute(startup.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                                      session->terminal, sizeof(session->terminal), NULL, NULL)) {
            session->process = launch(session, file_arguments, &startup.StartupInfo, EXTENDED_STARTUPINFO_PRESENT, FALSE);
        }
        DeleteProcThreadAttributeList(startup.lpAttributeList);
    }
    free(startup.lpAttributeList);
    return session->process != NULL;
}

void *smoke_open(void) {
    int count;
    wchar_t **args = CommandLineToArgvW(GetCommandLineW(), &count);
    if (!args || count != 2) {
        fputs("Usage: zeo run smoke/package.toml -- INSPECTOR.exe\n", stderr);
        if (args) LocalFree(args);
        return NULL;
    }
    struct session *session = calloc(1, sizeof(*session));
    int prepared = session && prepare(session, args[1]);
    LocalFree(args);
    if (prepared && redirected_check(session, L"--help", 0, "Usage:") &&
        redirected_check(session, file_arguments, 2, "requires an interactive Windows terminal") &&
        connect_terminal(session)) return session;

    fputs("Could not prepare the copied inspector and its ConPTY session\n", stderr);
    if (session) smoke_close(session);
    return NULL;
}

int smoke_expect(void *opaque, const unsigned char *text, int length) {
    struct session *session = opaque;
    char needle[128];
    if (length <= 0 || (size_t)length >= sizeof(needle)) return 0;
    memcpy(needle, text, length);
    needle[length] = '\0';
    ULONGLONG deadline = GetTickCount64() + timeout_ms;
    for (;;) {
        char *match = strstr(session->pending, needle);
        if (match) {
            const char *rest = match + length;
            session->pending_length -= rest - session->pending;
            memmove(session->pending, rest, session->pending_length + 1);
            printf("PASS %s\n", needle);
            fflush(stdout);
            return 1;
        }
        if (GetTickCount64() >= deadline) break;
        DWORD available;
        if (!PeekNamedPipe(session->output, NULL, 0, NULL, &available, NULL)) break;
        if (!available) {
            Sleep(5);
            continue;
        }
        if (session->pending_length == sizeof(session->pending) - 1) {
            size_t overlap = (size_t)length - 1;
            memmove(session->pending, session->pending + session->pending_length - overlap, overlap);
            session->pending_length = overlap;
        }
        DWORD space = (DWORD)(sizeof(session->pending) - 1 - session->pending_length);
        DWORD read;
        if (!ReadFile(session->output, session->pending + session->pending_length,
                      available < space ? available : space, &read, NULL)) break;
        session->pending_length += read;
        session->pending[session->pending_length] = '\0';
    }
    fprintf(stderr, "Missing %s in ConPTY output after %u ms or pipe closure:\n%s\n",
            needle, timeout_ms, session->pending);
    return 0;
}

struct key_write {
    HANDLE pipe;
    const unsigned char *key;
    DWORD length;
};

static DWORD WINAPI write_key(void *context) {
    struct key_write *write = context;
    DWORD written;
    return WriteFile(write->pipe, write->key, write->length, &written, NULL) && written == write->length;
}

int smoke_write(void *opaque, const unsigned char *key, int length) {
    struct session *session = opaque;
    if (length <= 0 || length > key_capacity) return 0;
    struct key_write write = {session->input, key, (DWORD)length};
    HANDLE thread = CreateThread(NULL, 0, write_key, &write, 0, NULL);
    if (!thread) return 0;
    DWORD code = 0;
    if (WaitForSingleObject(thread, timeout_ms) == WAIT_OBJECT_0) {
        GetExitCodeThread(thread, &code);
    } else {
        // Retry cancellation if the worker had yet to start its synchronous write.
        do {
            CancelSynchronousIo(thread);
        } while (WaitForSingleObject(thread, 5) == WAIT_TIMEOUT);
    }
    CloseHandle(thread);
    if (!code) fputs("Could not send key to ConPTY within 10 seconds\n", stderr);
    return code != 0;
}

static int wait_with_output(struct session *session) {
    ULONGLONG deadline = GetTickCount64() + timeout_ms;
    char discard[4096];
    for (;;) {
        DWORD state = WaitForSingleObject(session->process, 0);
        if (state == WAIT_OBJECT_0) return 1;
        if (state != WAIT_TIMEOUT) break;
        ULONGLONG now = GetTickCount64();
        if (now >= deadline) break;
        DWORD remaining = (DWORD)(deadline - now);

        // The child may still be writing after the alternate screen closes.
        DWORD available;
        if (!PeekNamedPipe(session->output, NULL, 0, NULL, &available, NULL)) {
            if (GetLastError() != ERROR_BROKEN_PIPE) break;
            if (WaitForSingleObject(session->process, remaining) == WAIT_OBJECT_0) return 1;
            break;
        }
        if (!available) {
            Sleep(remaining < 5 ? remaining : 5);
            continue;
        }
        DWORD read;
        if (!ReadFile(session->output, discard, available < sizeof(discard) ? available : sizeof(discard), &read, NULL) &&
            GetLastError() != ERROR_BROKEN_PIPE) break;
    }
    fputs("Could not drain the terminal and obtain child exit status within 10 seconds\n", stderr);
    return 0;
}

int smoke_wait(void *opaque) {
    struct session *session = opaque;
    if (!wait_with_output(session) || !expect_exit_code(session->process, 0)) return 0;
    puts("PASS clean quit from copied executable");
    return 1;
}
