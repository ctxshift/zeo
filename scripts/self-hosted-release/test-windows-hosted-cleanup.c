#include "windows-hosted.c"
#include <stdio.h>

static DWORD results[2];
static size_t calls;

static DWORD fake_stop(HANDLE target) {
    (void)target;
    if (calls >= ARRAYSIZE(results)) return ERROR_INVALID_DATA;
    return results[calls++];
}

static BOOL check_retry(DWORD first, DWORD second, DWORD expected, size_t count) {
    struct network_policy policy = {0};
    policy.cleanup_pending = TRUE;
    results[0] = first;
    results[1] = second;
    calls = 0;
    DWORD first_error = ERROR_SUCCESS;
    DWORD final_error = confirm_worker_cleanup(&policy, NULL, fake_stop, &first_error);
    if (first_error != first || final_error != expected || calls != count ||
        (policy.cleanup_pending != FALSE) != (expected != ERROR_SUCCESS)) return FALSE;

    // With unconfirmed cleanup these calls must return before touching Windows policy or accounts.
    if (policy.cleanup_pending) {
        DWORD exit_code = 0;
        return RemoveNetworkPolicy(&policy) == ERROR_BUSY &&
            RunWorker(&policy, NULL, NULL, NULL, NULL, NULL, 0, &exit_code,
                      &first_error, &final_error) == ERROR_BUSY &&
            final_error == ERROR_BUSY;
    }
    return TRUE;
}

static BOOL check_suspended_worker(const wchar_t *program, BOOL assign) {
    wchar_t command[] = L"test-windows-hosted-cleanup.exe child";
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process;
    if (!CreateProcessW(program, command, NULL, NULL, FALSE, CREATE_SUSPENDED,
                        NULL, NULL, &startup, &process)) return FALSE;
    HANDLE job = assign ? CreateJobObjectW(NULL, NULL) : NULL;
    BOOL assigned = job && AssignProcessToJobObject(job, process.hProcess);
    struct network_policy policy = {0};
    policy.cleanup_pending = TRUE;
    DWORD first_error = ERROR_SUCCESS;
    DWORD final_error = confirm_worker_cleanup(&policy, assigned ? job : process.hProcess,
        assigned ? stop_job : stop_suspended_worker, &first_error);
    DWORD exit_code = 0;
    BOOL stopped = WaitForSingleObject(process.hProcess, 5000) == WAIT_OBJECT_0 &&
                   GetExitCodeProcess(process.hProcess, &exit_code);
    if (job) CloseHandle(job);
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    return assigned == assign && stopped && exit_code == ERROR_PROCESS_ABORTED &&
        first_error == ERROR_SUCCESS && final_error == ERROR_SUCCESS && !policy.cleanup_pending;
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 1) return 1;
    if (!check_retry(ERROR_SUCCESS, ERROR_ACCESS_DENIED, ERROR_SUCCESS, 1) ||
        !check_retry(ERROR_TIMEOUT, ERROR_SUCCESS, ERROR_SUCCESS, 2) ||
        !check_retry(ERROR_TIMEOUT, ERROR_ACCESS_DENIED, ERROR_ACCESS_DENIED, 2)) {
        fputs("Cleanup retry or network policy guard failed\n", stderr);
        return 2;
    }
    if (!check_suspended_worker(argv[0], FALSE) || !check_suspended_worker(argv[0], TRUE)) {
        fputs("Suspended worker cleanup failed\n", stderr);
        return 3;
    }
    puts("Hosted cleanup controls passed");
    return 0;
}
