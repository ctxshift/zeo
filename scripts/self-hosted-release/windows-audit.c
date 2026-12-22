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
    HELPER_DRAIN_TIMEOUT_MS = 15000,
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

static const wchar_t *without_device_prefix(const wchar_t *path) {
    return wcsncmp(path, L"\\\\?\\", 4) == 0 ? path + 4 : path;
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
        const wchar_t *canonical = without_device_prefix(image);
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

typedef enum {
    AUDITED_PROCESS,
    AUDITED_PDB_SERVER,
    AUDITED_SYSTEM_CONSOLE
} ProcessKind;

typedef struct {
    DWORD pid;
    ProcessKind kind;
    HANDLE process;
    BOOL stopping;
    BOOL exit_reported;
    BOOL reconciled;
    BOOL listed;
} Debuggee;

typedef struct {
    Debuggee *processes;
    size_t count;
    size_t capacity;
    DWORD root;
    BOOL root_exited;
    int result;
} ProcessTree;

static Debuggee *debuggee_for(const ProcessTree *tree, DWORD pid) {
    for (size_t i = 0; i < tree->count; ++i) {
        if (tree->processes[i].pid == pid) return &tree->processes[i];
    }
    return NULL;
}

static int record_debuggee(ProcessTree *tree, DWORD pid, ProcessKind kind, HANDLE event_process) {
    if (!pid || GetProcessId(event_process) != pid) {
        SetLastError(ERROR_INVALID_DATA);
        return 0;
    }
    Debuggee *known = debuggee_for(tree, pid);
    if (known) {
        /* The owned handle pins this process ID until the record is retired. */
        if (known->kind == kind) {
            fwprintf(stderr, L"audit repeated create notification for debuggee %lu\n", pid);
            return 1;
        }
        SetLastError(ERROR_INVALID_DATA);
        return 0;
    }
    if (tree->count == tree->capacity) {
        if (tree->capacity > MAXDWORD / (2 * sizeof(Debuggee))) {
            SetLastError(ERROR_OUTOFMEMORY);
            return 0;
        }
        size_t capacity = tree->capacity ? tree->capacity * 2 : 16;
        Debuggee *processes = realloc(tree->processes, capacity * sizeof(Debuggee));
        if (!processes) {
            SetLastError(ERROR_OUTOFMEMORY);
            return 0;
        }
        tree->processes = processes;
        tree->capacity = capacity;
    }
    HANDLE owned = NULL;
    HANDLE current = GetCurrentProcess();
    if (!DuplicateHandle(current, event_process, current, &owned, SYNCHRONIZE, FALSE, 0)) return 0;
    if (kind == AUDITED_PDB_SERVER) {
        HANDLE server = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!server) {
            DWORD error = GetLastError();
            CloseHandle(owned);
            SetLastError(error);
            return 0;
        }
        CloseHandle(owned);
        owned = server;
    }
    tree->processes[tree->count++] = (Debuggee){pid, kind, owned, FALSE, FALSE, FALSE, FALSE};
    return 1;
}

static const wchar_t *process_kind(ProcessKind kind) {
    switch (kind) {
    case AUDITED_PDB_SERVER: return L"PDB server";
    case AUDITED_SYSTEM_CONSOLE: return L"system console host";
    default: return L"ordinary process";
    }
}

static BOOL only_helpers(const ProcessTree *tree) {
    for (size_t i = 0; i < tree->count; ++i) {
        const Debuggee *entry = &tree->processes[i];
        if (!entry->reconciled && entry->kind == AUDITED_PROCESS) return FALSE;
    }
    return TRUE;
}

static BOOL no_pending_debuggees(const ProcessTree *tree) {
    for (size_t i = 0; i < tree->count; ++i) {
        if (!tree->processes[i].reconciled) return FALSE;
    }
    return TRUE;
}

static int observe_exit(ProcessTree *tree, DWORD pid, DWORD exit_code) {
    Debuggee *entry = debuggee_for(tree, pid);
    if (!entry) {
        fwprintf(stderr, L"audit unexpected exit notification %lu\n", pid);
        return 0;
    }
    if (entry->reconciled || entry->exit_reported) {
        fwprintf(stderr, L"audit late or repeated exit notification for debuggee %lu\n", pid);
        return 1;
    }
    entry->exit_reported = TRUE;
    if (pid == tree->root && !tree->root_exited) {
        tree->root_exited = TRUE;
        tree->result = (int)exit_code;
    }
    return 1;
}

static void log_reaped_pdb_server(const Debuggee *entry) {
    if (entry->stopping) {
        fwprintf(stderr, L"audit reaped idle MSVC PDB server %lu\n", entry->pid);
    }
}

static int reap_reported_exits(ProcessTree *tree) {
    size_t i = 0;
    while (i < tree->count) {
        Debuggee *entry = &tree->processes[i];
        if (entry->exit_reported && !entry->reconciled) {
            DWORD wait = WaitForSingleObject(entry->process, 0);
            if (wait == WAIT_FAILED) return 0;
            if (wait == WAIT_OBJECT_0) {
                log_reaped_pdb_server(entry);
                CloseHandle(entry->process);
                *entry = tree->processes[--tree->count];
                continue;
            }
        }
        ++i;
    }
    return 1;
}

static int reconcile_job_exits(ProcessTree *tree) {
    for (size_t i = 0; i < tree->count; ++i) {
        Debuggee *entry = &tree->processes[i];
        if (entry->listed || entry->reconciled || entry->exit_reported) continue;
        DWORD wait = WaitForSingleObject(entry->process, 0);
        if (wait == WAIT_FAILED) return 0;
        if (wait == WAIT_OBJECT_0) {
            /* Keep the signaled handle to pin the PID for any late notification. */
            entry->reconciled = TRUE;
            log_reaped_pdb_server(entry);
            fwprintf(stderr, L"audit reconciled terminated debuggee %lu (%ls)\n",
                entry->pid, process_kind(entry->kind));
        }
    }
    return 1;
}

/* An additional job member may still have a queued CREATE_PROCESS event.
   Consider the snapshot complete only when every member has been audited. */
static int accounted_job(HANDLE job, ProcessTree *tree, BOOL diagnostic, BOOL reconcile) {
    size_t members = tree->count + 1;
    if (diagnostic && members < 64) members = 64;
    size_t bytes = offsetof(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) + members * sizeof(ULONG_PTR);
    JOBOBJECT_BASIC_PROCESS_ID_LIST *list = malloc(bytes);
    if (!list) {
        SetLastError(ERROR_OUTOFMEMORY);
        return -1;
    }
    if (!QueryInformationJobObject(job, JobObjectBasicProcessIdList, list, (DWORD)bytes, NULL)) {
        DWORD error = GetLastError();
        free(list);
        if (diagnostic) fwprintf(stderr, L"audit job snapshot failed (%lu)\n", error);
        SetLastError(error);
        return error == ERROR_MORE_DATA ? 0 : -1;
    }
    int accounted = list->NumberOfAssignedProcesses == list->NumberOfProcessIdsInList;
    if (reconcile) {
        for (size_t i = 0; i < tree->count; ++i) tree->processes[i].listed = FALSE;
    }
    if (diagnostic) {
        fwprintf(stderr, L"audit job assigned=%lu listed=%lu\n",
            list->NumberOfAssignedProcesses, list->NumberOfProcessIdsInList);
    }
    for (DWORD i = 0; i < list->NumberOfProcessIdsInList; ++i) {
        DWORD pid = (DWORD)list->ProcessIdList[i];
        Debuggee *known = debuggee_for(tree, pid);
        if (!known || known->reconciled) accounted = 0;
        if (known && reconcile) known->listed = TRUE;
        if (diagnostic && i < 24) {
            fwprintf(stderr, L"audit job member %lu (%ls)\n",
                pid, known ? process_kind(known->kind) : L"no pending debuggee record");
        }
    }
    free(list);
    if (accounted && reconcile && !reconcile_job_exits(tree)) return -1;
    return accounted;
}

static int stop_pdb_servers(HANDLE job, ProcessTree *tree) {
    for (size_t i = 0; i < tree->count; ++i) {
        Debuggee *entry = &tree->processes[i];
        if (entry->kind != AUDITED_PDB_SERVER || entry->stopping ||
            entry->reconciled || entry->exit_reported) continue;
        BOOL in_job;
        if (!IsProcessInJob(entry->process, job, &in_job)) return 0;
        if (!in_job) {
            if (WaitForSingleObject(entry->process, 0) != WAIT_OBJECT_0) {
                SetLastError(ERROR_ACCESS_DENIED);
                return 0;
            }
        } else if (!TerminateProcess(entry->process, ERROR_PROCESS_ABORTED)) {
            DWORD error = GetLastError();
            if (WaitForSingleObject(entry->process, 0) != WAIT_OBJECT_0) {
                SetLastError(error);
                return 0;
            }
        }
        entry->stopping = TRUE;
        fwprintf(stderr, L"audit stopping idle MSVC PDB server %lu\n", entry->pid);
    }
    return 1;
}

static int check_drain(ProcessTree *tree, HANDLE job, BOOL quiet, ULONGLONG now,
                       ULONGLONG *helper_deadline) {
    if (!tree->root_exited) return 0;
    if (!reap_reported_exits(tree)) return -1;
    BOOL helpers_only = only_helpers(tree);
    if (!helpers_only) *helper_deadline = 0;
    if (!quiet && *helper_deadline) return 0;

    /* A missing ordinary exit must not let continuous helper events defer the deadline.
       Only the quiet path below can stop a server or finish the audit. */
    int accounted = accounted_job(job, tree, FALSE, TRUE);
    if (accounted < 0) return -1;
    if (!accounted || !only_helpers(tree)) return 0;

    /* A stream of helper events must not keep extending shutdown. */
    if (!*helper_deadline) *helper_deadline = now + HELPER_DRAIN_TIMEOUT_MS;
    if (!quiet) return 0;
    if (no_pending_debuggees(tree)) return 1;

    /* Only stop servers after a quiet poll and an accounted job snapshot. */
    if (!stop_pdb_servers(job, tree)) {
        DWORD error = GetLastError();
        accounted_job(job, tree, TRUE, FALSE);
        SetLastError(error);
        return -1;
    }
    return 0;
}

static ULONGLONG audit_deadline(ULONGLONG last_event, ULONGLONG helper_deadline) {
    ULONGLONG idle_deadline = last_event + DEBUG_IDLE_TIMEOUT_MS;
    return helper_deadline && helper_deadline < idle_deadline ? helper_deadline : idle_deadline;
}

static int trace_timeout(HANDLE job, ProcessTree *tree) {
    size_t pending = 0;
    for (size_t i = 0; i < tree->count; ++i) {
        if (!tree->processes[i].reconciled) ++pending;
    }
    fwprintf(stderr, L"audit timeout root=%lu exited=%d result=%d pending=%zu\n",
        tree->root, tree->root_exited, tree->result, pending);
    for (size_t i = 0, shown = 0; i < tree->count && shown < 24; ++i) {
        const Debuggee *entry = &tree->processes[i];
        if (entry->reconciled) continue;
        fwprintf(stderr, L"audit timeout pending debuggee %lu (%ls, stopping=%d, exit=%d, wait=%lu)\n",
            entry->pid, process_kind(entry->kind), entry->stopping, entry->exit_reported,
            WaitForSingleObject(entry->process, 0));
        ++shown;
    }
    accounted_job(job, tree, TRUE, FALSE);
    SetLastError(ERROR_SEM_TIMEOUT);
    return win_error(L"WaitForDebugEvent");
}

static int trace_events(ProcessTree *tree, HANDLE job, const wchar_t *allow) {
    wchar_t path[PATH_CAPACITY];
    wchar_t system_console[MAX_PATH];
    UINT system_len = GetSystemDirectoryW(system_console, MAX_PATH);
    if (!system_len) return win_error(L"GetSystemDirectory");
    const wchar_t console_name[] = L"\\conhost.exe";
    if (system_len > MAX_PATH - ARRAYSIZE(console_name)) {
        SetLastError(ERROR_INSUFFICIENT_BUFFER);
        return win_error(L"GetSystemDirectory");
    }
    wcscat_s(system_console, MAX_PATH, console_name);
    ULONGLONG last_event = GetTickCount64();
    ULONGLONG helper_deadline = 0;
    BOOL quiet = FALSE;
    for (;;) {
        int drained = check_drain(tree, job, quiet, GetTickCount64(), &helper_deadline);
        if (drained < 0) return win_error(L"check debuggee drain");
        ULONGLONG now = GetTickCount64();
        ULONGLONG deadline = audit_deadline(last_event, helper_deadline);
        if (!drained && now >= deadline) return trace_timeout(job, tree);
        DWORD wait = drained ? 0 : (DWORD)(deadline - now);
        /* Job membership can update after the final exit event is continued. */
        if (tree->root_exited && wait > COMPLETION_RECHECK_MS) wait = COMPLETION_RECHECK_MS;
        DEBUG_EVENT event;
        if (!WaitForDebugEvent(&event, wait)) {
            DWORD error = GetLastError();
            if (error == ERROR_SEM_TIMEOUT || error == WAIT_TIMEOUT) {
                if (drained) return tree->result;
                quiet = TRUE;
                continue;
            }
            return win_error(L"WaitForDebugEvent");
        }
        quiet = FALSE;
        last_event = GetTickCount64();
        DWORD action = DBG_CONTINUE;
        switch (event.dwDebugEventCode) {
        case CREATE_PROCESS_DEBUG_EVENT: {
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
            ProcessKind kind = AUDITED_PROCESS;
            Debuggee *known = debuggee_for(tree, event.dwProcessId);
            if (known) {
                kind = known->kind;
            } else if (event.dwProcessId != tree->root || tree->root_exited) {
                if (_wcsicmp(name(path), L"mspdbsrv.exe") == 0) kind = AUDITED_PDB_SERVER;
                else if (_wcsicmp(without_device_prefix(path), system_console) == 0) {
                    kind = AUDITED_SYSTEM_CONSOLE;
                }
            }
            if (!record_debuggee(tree, event.dwProcessId, kind, event.u.CreateProcessInfo.hProcess)) {
                return win_error(L"record debuggee");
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
            if (!observe_exit(tree, event.dwProcessId, event.u.ExitProcess.dwExitCode)) return AUDIT_FAILURE;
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
        if (event.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT && !reap_reported_exits(tree)) {
            return win_error(L"wait for reported exit");
        }
    }
}

static int traced(PROCESS_INFORMATION process, HANDLE job, const wchar_t *allow) {
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    ProcessTree tree = {0};
    tree.root = process.dwProcessId;
    tree.result = AUDIT_FAILURE;
    int result = trace_events(&tree, job, allow);
    for (size_t i = 0; i < tree.count; ++i) {
        CloseHandle(tree.processes[i].process);
    }
    free(tree.processes);
    return result;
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
