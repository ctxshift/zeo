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

static void close_child(PROCESS_INFORMATION *child) {
    if (child->hProcess) {
        if (WaitForSingleObject(child->hProcess, 0) != WAIT_OBJECT_0) {
            TerminateProcess(child->hProcess, AUDIT_FAILURE);
            WaitForSingleObject(child->hProcess, 5000);
        }
        CloseHandle(child->hProcess);
    }
    if (child->hThread) CloseHandle(child->hThread);
}

static int check_helper_drain(const wchar_t *program) {
    ProcessTree tree = {0};
    tree.root_exited = TRUE;
    HANDLE job = CreateJobObjectW(NULL, NULL);
    PROCESS_INFORMATION server = {0}, ordinary = {0};
    ULONGLONG helper_deadline = 0;
    const ULONGLONG first_event = 1000;
    int passed = 0;
    CHECK(job && start_child(program, &server) && start_child(program, &ordinary));
    CHECK(AssignProcessToJobObject(job, server.hProcess));
    CHECK(record_debuggee(&tree, server.dwProcessId, AUDITED_PDB_SERVER, server.hProcess));
    CHECK(check_drain(&tree, job, FALSE, first_event, &helper_deadline) == 0);
    CHECK(helper_deadline == first_event + HELPER_DRAIN_TIMEOUT_MS);
    for (ULONGLONG event_time = first_event + 1; event_time <= helper_deadline; ++event_time) {
        CHECK(check_drain(&tree, job, FALSE, event_time, &helper_deadline) == 0);
        CHECK(audit_deadline(event_time, helper_deadline) == first_event + HELPER_DRAIN_TIMEOUT_MS);
        CHECK(!debuggee_for(&tree, server.dwProcessId)->stopping);
    }

    CHECK(AssignProcessToJobObject(job, ordinary.hProcess));
    CHECK(check_drain(&tree, job, TRUE, first_event, &helper_deadline) == 0);
    CHECK(!debuggee_for(&tree, server.dwProcessId)->stopping);
    CHECK(record_debuggee(&tree, ordinary.dwProcessId, AUDITED_PROCESS, ordinary.hProcess));
    CHECK(check_drain(&tree, job, FALSE, first_event, &helper_deadline) == 0);
    CHECK(!helper_deadline && audit_deadline(first_event, helper_deadline) == first_event + DEBUG_IDLE_TIMEOUT_MS);

    CHECK(TerminateProcess(ordinary.hProcess, 0) && WaitForSingleObject(ordinary.hProcess, 5000) == WAIT_OBJECT_0);
    ULONGLONG settle_until = GetTickCount64() + 5000;
    while (!debuggee_for(&tree, ordinary.dwProcessId)->reconciled) {
        CHECK(GetTickCount64() < settle_until);
        CHECK(check_drain(&tree, job, FALSE, first_event, &helper_deadline) == 0);
        CHECK(!debuggee_for(&tree, server.dwProcessId)->stopping);
        Sleep(10);
    }
    CHECK(check_drain(&tree, job, FALSE, first_event, &helper_deadline) == 0);
    CHECK(record_debuggee(&tree, ordinary.dwProcessId, AUDITED_PROCESS, ordinary.hProcess));
    CHECK(check_drain(&tree, job, FALSE, first_event + 100, &helper_deadline) == 0);
    CHECK(helper_deadline == first_event + HELPER_DRAIN_TIMEOUT_MS);

    settle_until = GetTickCount64() + 5000;
    while (!debuggee_for(&tree, server.dwProcessId)->stopping) {
        CHECK(GetTickCount64() < settle_until);
        CHECK(check_drain(&tree, job, TRUE, GetTickCount64(), &helper_deadline) == 0);
        Sleep(10);
    }
    CHECK(WaitForSingleObject(server.hProcess, 5000) == WAIT_OBJECT_0);
    settle_until = GetTickCount64() + 5000;
    for (;;) {
        CHECK(GetTickCount64() < settle_until);
        int drained = check_drain(&tree, job, TRUE, GetTickCount64(), &helper_deadline);
        CHECK(drained >= 0);
        if (drained) break;
        Sleep(10);
    }
    CHECK(debuggee_for(&tree, server.dwProcessId)->reconciled);
    passed = 1;
done:
    close_child(&server);
    close_child(&ordinary);
    if (job) CloseHandle(job);
    for (size_t i = 0; i < tree.count; ++i) CloseHandle(tree.processes[i].process);
    free(tree.processes);
    return passed;
}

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
    tree.root = outside.dwProcessId;
    CHECK(observe_exit(&tree, outside.dwProcessId, 37) && reap_reported_exits(&tree));
    CHECK(tree.root_exited && tree.result == 37);
    CHECK(debuggee_for(&tree, outside.dwProcessId) && !no_pending_debuggees(&tree));
    CHECK(TerminateProcess(outside.hProcess, 0) && WaitForSingleObject(outside.hProcess, 5000) == WAIT_OBJECT_0);
    CHECK(TerminateProcess(pending.hProcess, 0) && WaitForSingleObject(pending.hProcess, 5000) == WAIT_OBJECT_0);
    /* Model the original root PID appearing in a subsequent process record. */
    tree.root = pending.dwProcessId;
    CHECK(observe_exit(&tree, pending.dwProcessId, 99) && reap_reported_exits(&tree));
    CHECK(tree.result == 37);
    CHECK(no_pending_debuggees(&tree) && tree.count == 1 &&
        debuggee_for(&tree, dead.dwProcessId)->reconciled);

    CHECK(check_helper_drain(argv[0]));
    puts("Windows audit handle, deadline and job reconciliation controls passed");
    result = 0;
done:
    if (duplicate) CloseHandle(duplicate);
    PROCESS_INFORMATION children[] = {dead, outside, pending};
    for (size_t i = 0; i < ARRAYSIZE(children); ++i) close_child(&children[i]);
    if (job) CloseHandle(job);
    for (size_t i = 0; i < tree.count; ++i) CloseHandle(tree.processes[i].process);
    free(tree.processes);
    return result;
}
