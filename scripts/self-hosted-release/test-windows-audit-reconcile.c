#define wmain windows_audit_main
#include "windows-audit.c"
#undef wmain

static BOOL start_child(const wchar_t *program, PROCESS_INFORMATION *process) {
    wchar_t command[] = L"reconcile.exe child";
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    return CreateProcessW(program, command, NULL, NULL, FALSE,
        CREATE_NO_WINDOW | CREATE_SUSPENDED, NULL, NULL, &startup, process);
}

#define CHECK(condition) do { \
    if (!(condition)) { fprintf(stderr, "reconciliation control at line %d failed\n", __LINE__); goto done; } \
} while (0)

int wmain(int argc, wchar_t **argv) {
    if (argc == 2) return STILL_ACTIVE;
    if (argc != 1) return 2;
    ProcessTree tree = {0};
    HANDLE job = CreateJobObjectW(NULL, NULL);
    PROCESS_INFORMATION dead = {0}, outside = {0}, pending = {0};
    HANDLE duplicate = NULL;
    int result = 1;
    CHECK(job && start_child(argv[0], &dead) && start_child(argv[0], &outside) &&
        start_child(argv[0], &pending));
    CHECK(record_debuggee(&tree, dead.dwProcessId, AUDITED_PROCESS, dead.hProcess));
    CHECK(record_debuggee(&tree, outside.dwProcessId, AUDITED_PROCESS, outside.hProcess));
    CHECK(AssignProcessToJobObject(job, dead.hProcess));
    CHECK(ResumeThread(dead.hThread) != (DWORD)-1 && WaitForSingleObject(dead.hProcess, 5000) == WAIT_OBJECT_0);
    CloseHandle(dead.hProcess);
    dead.hProcess = NULL;

    CHECK(AssignProcessToJobObject(job, pending.hProcess));
    CHECK(accounted_job(job, &tree, FALSE, TRUE) == 0);
    CHECK(!debuggee_for(&tree, dead.dwProcessId)->reconciled);
    CHECK(!no_pending_debuggees(&tree));

    CHECK(record_debuggee(&tree, pending.dwProcessId, AUDITED_PROCESS, pending.hProcess));
    ULONGLONG deadline = GetTickCount64() + 5000;
    while (!debuggee_for(&tree, dead.dwProcessId)->reconciled) {
        if (GetTickCount64() >= deadline) {
            accounted_job(job, &tree, TRUE, FALSE);
            CHECK(FALSE);
        }
        CHECK(accounted_job(job, &tree, FALSE, TRUE) >= 0);
        Sleep(10);
    }
    CHECK(!debuggee_for(&tree, outside.dwProcessId)->reconciled &&
        !debuggee_for(&tree, pending.dwProcessId)->reconciled);
    CHECK(!only_helpers(&tree) && !no_pending_debuggees(&tree));

    HANDLE current = GetCurrentProcess();
    CHECK(DuplicateHandle(current, debuggee_for(&tree, dead.dwProcessId)->process,
        current, &duplicate, SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, 0));
    CHECK(record_debuggee(&tree, dead.dwProcessId, AUDITED_PROCESS, duplicate));
    CHECK(!record_debuggee(&tree, dead.dwProcessId, AUDITED_PROCESS, outside.hProcess));
    CHECK(observe_exit(&tree, dead.dwProcessId, STILL_ACTIVE) &&
        observe_exit(&tree, dead.dwProcessId, STILL_ACTIVE));
    CHECK(!observe_exit(&tree, 0, 0));

    /* An exit notification alone does not make a live process eligible for removal. */
    CHECK(observe_exit(&tree, outside.dwProcessId, 0) && reap_reported_exits(&tree));
    CHECK(debuggee_for(&tree, outside.dwProcessId) && !no_pending_debuggees(&tree));
    CHECK(TerminateProcess(outside.hProcess, 0) && WaitForSingleObject(outside.hProcess, 5000) == WAIT_OBJECT_0);
    CHECK(TerminateProcess(pending.hProcess, 0) && WaitForSingleObject(pending.hProcess, 5000) == WAIT_OBJECT_0);
    CHECK(observe_exit(&tree, pending.dwProcessId, 0) && reap_reported_exits(&tree));
    CHECK(no_pending_debuggees(&tree) && tree.count == 1 &&
        debuggee_for(&tree, dead.dwProcessId)->reconciled);

    puts("Windows audit handle and job reconciliation controls passed");
    result = 0;
done:
    if (duplicate) CloseHandle(duplicate);
    PROCESS_INFORMATION children[] = {dead, outside, pending};
    for (size_t i = 0; i < ARRAYSIZE(children); ++i) {
        if (children[i].hProcess) {
            if (WaitForSingleObject(children[i].hProcess, 0) != WAIT_OBJECT_0) {
                TerminateProcess(children[i].hProcess, AUDIT_FAILURE);
                WaitForSingleObject(children[i].hProcess, 5000);
            }
            CloseHandle(children[i].hProcess);
        }
        if (children[i].hThread) CloseHandle(children[i].hThread);
    }
    if (job) CloseHandle(job);
    for (size_t i = 0; i < tree.count; ++i) CloseHandle(tree.processes[i].process);
    free(tree.processes);
    return result;
}
