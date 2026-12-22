#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <windows.h>
#include <iphlpapi.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

enum {
    AUDIT_FAILURE = 125,
    FORBIDDEN = 126,
    PATH_CAPACITY = 32768,
    SERVER_CAPACITY = 16,
    DEBUG_IDLE_TIMEOUT_MS = 600000,
    COMPLETION_RECHECK_MS = 25
};

static int win_error(const wchar_t *operation) {
    fwprintf(stderr, L"audit: %ls failed (%lu)\n", operation, GetLastError());
    return AUDIT_FAILURE;
}

static const wchar_t *name(const wchar_t *path) {
    const wchar_t *slash = wcsrchr(path, L'\\');
    return slash ? slash + 1 : path;
}

static int permitted(const wchar_t *image, const wchar_t *allow_path) {
    wchar_t line[PATH_CAPACITY];
    FILE *allow = _wfopen(allow_path, L"rt, ccs=UTF-8");
    if (!allow) return 0;
    while (fgetws(line, PATH_CAPACITY, allow)) {
        line[wcscspn(line, L"\r\n")] = 0;
        for (wchar_t *c = line; *c; ++c) {
            if (*c == L'/') *c = L'\\';
        }
        const wchar_t *canonical = image;
        if (wcsncmp(canonical, L"\\\\?\\", 4) == 0) canonical += 4;
        if (line[0] == L'*') {
            const wchar_t *directory = line + 1;
            size_t count = wcslen(directory);
            if (_wcsnicmp(directory, canonical, count) == 0 &&
                wcsncmp(canonical + count, L".zeo-build-", 11) == 0) {
                const wchar_t *suffix = canonical + count + 11;
                size_t digits = wcsspn(suffix, L"0123456789abcdef");
                if (digits == 32 && _wcsicmp(suffix + digits, L"\\image.exe") == 0) {
                    fclose(allow);
                    return 1;
                }
            }
        }
        if (_wcsicmp(line, canonical) == 0) {
            fclose(allow);
            return 1;
        }
    }
    fclose(allow);
    return 0;
}

typedef struct {
    DWORD pid;
    HANDLE process;
} CompilerServer;

/* CREATE_PROCESS debug notifications may arrive after the root has exited.
   A child already counted in the job still has to be audited. */
static int job_contains_only_servers(HANDLE job, const CompilerServer *servers, unsigned count) {
    union {
        JOBOBJECT_BASIC_PROCESS_ID_LIST info;
        unsigned char bytes[offsetof(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) +
                            (SERVER_CAPACITY + 1) * sizeof(ULONG_PTR)];
    } list;
    if (!QueryInformationJobObject(job, JobObjectBasicProcessIdList, &list, sizeof(list), NULL)) {
        if (GetLastError() == ERROR_MORE_DATA) return 0;
        return -1;
    }
    if (list.info.NumberOfAssignedProcesses != list.info.NumberOfProcessIdsInList) return 0;
    for (DWORD index = 0; index < list.info.NumberOfProcessIdsInList; ++index) {
        unsigned server = 0;
        while (server < count && servers[server].pid != list.info.ProcessIdList[index]) ++server;
        if (server == count) return 0;
    }
    return 1;
}

static int traced(PROCESS_INFORMATION process, HANDLE job, const wchar_t *allow) {
    wchar_t path[PATH_CAPACITY];
    unsigned live = 0;
    unsigned servers = 0;
    CompilerServer compiler_servers[SERVER_CAPACITY];
    int root_exited = 0;
    int result = AUDIT_FAILURE;
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    ULONGLONG last_event = GetTickCount64();
    for (;;) {
        int completion_pending = root_exited && live == servers;
        if (completion_pending) {
            int complete = job_contains_only_servers(job, compiler_servers, servers);
            if (complete < 0) return win_error(L"QueryInformationJobObject");
            if (complete) {
                /* The approved MSVC PDB server may idle after all replay processes exit. */
                for (unsigned index = 0; index < servers; ++index) {
                    CompilerServer server = compiler_servers[index];
                    if (DebugActiveProcessStop(server.pid)) {
                        fwprintf(stderr, L"audit detached idle MSVC PDB server %lu\n", server.pid);
                    } else {
                        DWORD error = GetLastError();
                        if (WaitForSingleObject(server.process, 0) != WAIT_OBJECT_0) {
                            SetLastError(error);
                            return win_error(L"detach idle MSVC PDB server");
                        }
                    }
                }
                return result;
            }
        }

        ULONGLONG elapsed = GetTickCount64() - last_event;
        if (elapsed >= DEBUG_IDLE_TIMEOUT_MS) {
            SetLastError(ERROR_SEM_TIMEOUT);
            return win_error(L"WaitForDebugEvent");
        }
        DWORD wait = DEBUG_IDLE_TIMEOUT_MS - (DWORD)elapsed;
        /* Job membership can update after the final exit event is continued. */
        if (completion_pending && wait > COMPLETION_RECHECK_MS) wait = COMPLETION_RECHECK_MS;
        DEBUG_EVENT event;
        if (!WaitForDebugEvent(&event, wait)) {
            DWORD error = GetLastError();
            if (completion_pending && (error == ERROR_SEM_TIMEOUT || error == WAIT_TIMEOUT)) continue;
            return win_error(L"WaitForDebugEvent");
        }
        last_event = GetTickCount64();
        DWORD action = DBG_CONTINUE;
        switch (event.dwDebugEventCode) {
        case CREATE_PROCESS_DEBUG_EVENT: {
            ++live;
            DWORD length = PATH_CAPACITY;
            if (!QueryFullProcessImageNameW(event.u.CreateProcessInfo.hProcess, 0, path, &length)) {
                return win_error(L"QueryFullProcessImageName");
            }
            if (event.u.CreateProcessInfo.hFile) {
                DWORD canonical = GetFinalPathNameByHandleW(event.u.CreateProcessInfo.hFile,
                    path, PATH_CAPACITY, FILE_NAME_NORMALIZED);
                CloseHandle(event.u.CreateProcessInfo.hFile);
                if (!canonical || canonical >= PATH_CAPACITY) return win_error(L"normalize image path");
            }
            fwprintf(stderr, L"audit exec %lu %ls\n", event.dwProcessId, path);
            if (!permitted(path, allow)) {
                fwprintf(stderr, L"audit forbidden exec %ls\n", path);
                return FORBIDDEN;
            }
            if (_wcsicmp(name(path), L"mspdbsrv.exe") == 0) {
                if (servers == SERVER_CAPACITY) return AUDIT_FAILURE;
                compiler_servers[servers++] = (CompilerServer){
                    event.dwProcessId, event.u.CreateProcessInfo.hProcess
                };
            }
            break;
        }
        case LOAD_DLL_DEBUG_EVENT: {
            HANDLE file = event.u.LoadDll.hFile;
            if (!file) break;
            DWORD length = GetFinalPathNameByHandleW(file, path, PATH_CAPACITY, FILE_NAME_OPENED);
            CloseHandle(file);
            if (!length || length >= PATH_CAPACITY) break;
            const wchar_t *dll = name(path);
            if (_wcsnicmp(dll, L"python", 6) == 0 || _wcsnicmp(dll, L"lua", 3) == 0 ||
                _wcsnicmp(dll, L"liblua", 6) == 0 || _wcsnicmp(dll, L"libpython", 9) == 0) {
                fwprintf(stderr, L"audit forbidden interpreter library %ls\n", path);
                return FORBIDDEN;
            }
            break;
        }
        case EXIT_PROCESS_DEBUG_EVENT:
            --live;
            for (unsigned index = 0; index < servers; ++index) {
                if (compiler_servers[index].pid == event.dwProcessId) {
                    compiler_servers[index] = compiler_servers[--servers];
                    break;
                }
            }
            if (event.dwProcessId == process.dwProcessId) {
                root_exited = 1;
                result = (int)event.u.ExitProcess.dwExitCode;
            }
            break;
        case EXCEPTION_DEBUG_EVENT:
            if (event.u.Exception.ExceptionRecord.ExceptionCode != EXCEPTION_BREAKPOINT &&
                event.u.Exception.ExceptionRecord.ExceptionCode != EXCEPTION_SINGLE_STEP) {
                action = DBG_EXCEPTION_NOT_HANDLED;
            }
            break;
        }
        if (!ContinueDebugEvent(event.dwProcessId, event.dwThreadId, action)) {
            return win_error(L"ContinueDebugEvent");
        }
    }
}

static wchar_t *quote_command(wchar_t **args) {
    size_t length = 1;
    for (wchar_t **arg = args; *arg; ++arg) length += 2 * wcslen(*arg) + 3;
    wchar_t *line = calloc(length, sizeof(wchar_t));
    if (!line) return NULL;
    wchar_t *dst = line;
    for (wchar_t **arg = args; *arg; ++arg) {
        if (arg != args) *dst++ = L' ';
        *dst++ = L'"';
        const wchar_t *src = *arg;
        for (;;) {
            size_t slash = 0;
            while (*src == L'\\') {
                ++src;
                ++slash;
            }
            if (!*src || *src == L'"') slash *= 2;
            while (slash--) *dst++ = L'\\';
            if (!*src) break;
            if (*src == L'"') *dst++ = L'\\';
            *dst++ = *src++;
        }
        *dst++ = L'"';
    }
    return line;
}

static int disconnected(void) {
    ULONG size = 0;
    ULONG flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    ULONG status = GetAdaptersAddresses(AF_UNSPEC, flags, NULL, NULL, &size);
    if (status == ERROR_NO_DATA) return 1;
    if (status != ERROR_BUFFER_OVERFLOW) return 0;
    IP_ADAPTER_ADDRESSES *list = malloc(size);
    if (!list) return 0;
    status = GetAdaptersAddresses(AF_UNSPEC, flags, NULL, list, &size);
    int offline = status == ERROR_SUCCESS;
    if (offline) {
        for (IP_ADAPTER_ADDRESSES *adapter = list; adapter; adapter = adapter->Next) {
            if (adapter->IfType != IF_TYPE_SOFTWARE_LOOPBACK && adapter->OperStatus == IfOperStatusUp) {
                fwprintf(stderr, L"audit: active network adapter: %ls\n", adapter->FriendlyName);
                offline = 0;
            }
        }
    }
    free(list);
    return offline;
}
int wmain(int argc, wchar_t **argv) {
    if (argc < 5 || (wcscmp(argv[1], L"offline") != 0 && wcscmp(argv[1], L"smoke") != 0)) {
        fwprintf(stderr, L"usage: windows-audit offline|smoke WORKSPACE ALLOWLIST PROGRAM [ARG...]\n");
        return AUDIT_FAILURE;
    }
    int offline = wcscmp(argv[1], L"offline") == 0;
    if (offline && !disconnected()) {
        fwprintf(stderr, L"audit: offline replay requires a disconnected guest\n");
        return AUDIT_FAILURE;
    }
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    wchar_t *command = quote_command(argv + 4);
    if (!command) return AUDIT_FAILURE;
    HANDLE job = CreateJobObjectW(NULL, NULL);
    if (!job) {
        int failed = win_error(L"CreateJobObject");
        free(command);
        return failed;
    }
    PROCESS_INFORMATION process;
    BOOL started = CreateProcessW(NULL, command, NULL, NULL, TRUE, DEBUG_PROCESS | CREATE_SUSPENDED,
                                  NULL, argv[2], &startup, &process);
    DWORD error = GetLastError();
    free(command);
    if (!started) {
        CloseHandle(job);
        SetLastError(error);
        return win_error(L"CreateProcess");
    }
    if (!AssignProcessToJobObject(job, process.hProcess)) {
        int failed = win_error(L"AssignProcessToJobObject");
        TerminateProcess(process.hProcess, AUDIT_FAILURE);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        CloseHandle(job);
        return failed;
    }
    if (ResumeThread(process.hThread) == (DWORD)-1) {
        int failed = win_error(L"ResumeThread");
        TerminateJobObject(job, AUDIT_FAILURE);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        CloseHandle(job);
        return failed;
    }
    int result = traced(process, job, argv[3]);
    if (result == AUDIT_FAILURE || result == FORBIDDEN) TerminateJobObject(job, result);
    CloseHandle(job);
    if (offline && !disconnected()) return AUDIT_FAILURE;
    return result;
}
