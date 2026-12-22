#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <initguid.h>
#include <fwpmu.h>
#include <sddl.h>
#include <wchar.h>

__declspec(dllexport) DWORD DenyNetwork(const wchar_t *sid, HANDLE *session_handle) {
    FWPM_SESSION0 session = {0};
    session.displayData.name = L"Zeo hosted distribution qualification";
    session.flags = FWPM_SESSION_FLAG_DYNAMIC;
    HANDLE engine = NULL;
    DWORD status = FwpmEngineOpen0(NULL, RPC_C_AUTHN_WINNT, NULL, &session, &engine);
    if (status != ERROR_SUCCESS) return status;

    wchar_t sddl[256];
    PSECURITY_DESCRIPTOR descriptor = NULL;
    ULONG descriptor_size = 0;
    if (swprintf_s(sddl, ARRAYSIZE(sddl), L"D:(A;;0x1;;;%ls)", sid) < 0) {
        status = ERROR_INVALID_PARAMETER;
    } else if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
                   sddl, SDDL_REVISION_1, &descriptor, &descriptor_size)) {
        status = GetLastError();
    }

    FWP_BYTE_BLOB acl = {descriptor_size, descriptor};
    FWPM_FILTER_CONDITION0 condition = {0};
    condition.fieldKey = FWPM_CONDITION_ALE_USER_ID;
    condition.matchType = FWP_MATCH_EQUAL;
    condition.conditionValue.type = FWP_SECURITY_DESCRIPTOR_TYPE;
    condition.conditionValue.sd = &acl;

    const GUID *layers[] = {
        &FWPM_LAYER_ALE_AUTH_CONNECT_V4, &FWPM_LAYER_ALE_AUTH_CONNECT_V6,
        &FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, &FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6
    };
    FWPM_FILTER0 filter = {0};
    filter.displayData.name = L"Deny IP traffic for the Zeo replay account";
    filter.subLayerKey = FWPM_SUBLAYER_UNIVERSAL;
    filter.numFilterConditions = 1;
    filter.filterCondition = &condition;
    filter.action.type = FWP_ACTION_BLOCK;

    if (status == ERROR_SUCCESS) status = FwpmTransactionBegin0(engine, 0);
    for (size_t i = 0; status == ERROR_SUCCESS && i < ARRAYSIZE(layers); ++i) {
        filter.layerKey = *layers[i];
        status = FwpmFilterAdd0(engine, &filter, NULL, NULL);
    }
    if (status == ERROR_SUCCESS) status = FwpmTransactionCommit0(engine);
    LocalFree(descriptor);
    if (status != ERROR_SUCCESS) {
        FwpmEngineClose0(engine);
        return status;
    }
    *session_handle = engine;
    return ERROR_SUCCESS;
}

__declspec(dllexport) DWORD CloseNetworkPolicy(HANDLE engine) {
    return FwpmEngineClose0(engine);
}

static DWORD stop_suspended_worker(HANDLE process) {
    BOOL terminated = TerminateProcess(process, ERROR_PROCESS_ABORTED);
    DWORD error = terminated ? ERROR_SUCCESS : GetLastError();
    DWORD wait = WaitForSingleObject(process, 5000);
    if (wait == WAIT_OBJECT_0) return ERROR_SUCCESS;
    if (wait == WAIT_FAILED) return GetLastError();
    return error == ERROR_SUCCESS ? ERROR_TIMEOUT : error;
}

static DWORD stop_job(HANDLE job) {
    if (!TerminateJobObject(job, ERROR_PROCESS_ABORTED)) return GetLastError();
    ULONGLONG deadline = GetTickCount64() + 5000;
    for (;;) {
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting;
        if (!QueryInformationJobObject(job, JobObjectBasicAccountingInformation,
                                       &accounting, sizeof(accounting), NULL)) {
            return GetLastError();
        }
        if (accounting.ActiveProcesses == 0) return ERROR_SUCCESS;
        if (GetTickCount64() >= deadline) return ERROR_TIMEOUT;
        Sleep(10);
    }
}

__declspec(dllexport) DWORD RunWorker(const wchar_t *user, const wchar_t *password,
                                      const wchar_t *shell, wchar_t *command,
                                      const wchar_t *directory, DWORD timeout, DWORD *exit_code,
                                      DWORD *cleanup_error) {
    *cleanup_error = ERROR_SUCCESS;
    HANDLE job = CreateJobObjectW(NULL, NULL);
    if (job == NULL) return GetLastError();

    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process = {0};
    DWORD status = ERROR_SUCCESS;
    BOOL assigned = FALSE;
    if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits))) {
        status = GetLastError();
    } else if (!CreateProcessWithLogonW(user, L".", password, 0, shell, command,
                                       CREATE_NO_WINDOW | CREATE_SUSPENDED, NULL,
                                       directory, &startup, &process)) {
        status = GetLastError();
    } else {
        assigned = AssignProcessToJobObject(job, process.hProcess);
        if (!assigned || ResumeThread(process.hThread) == (DWORD)-1) {
            status = GetLastError();
        } else {
            DWORD wait = WaitForSingleObject(process.hProcess, timeout);
            if (wait == WAIT_TIMEOUT) {
                status = ERROR_TIMEOUT;
            } else if (wait != WAIT_OBJECT_0 || !GetExitCodeProcess(process.hProcess, exit_code)) {
                status = GetLastError();
            }
        }
    }
    // The controller keeps the WFP session open during shutdown and its bounded retry.
    if (assigned) {
        *cleanup_error = stop_job(job);
        if (*cleanup_error != ERROR_SUCCESS) stop_job(job);
    } else if (process.hProcess) {
        *cleanup_error = stop_suspended_worker(process.hProcess);
        if (*cleanup_error != ERROR_SUCCESS) stop_suspended_worker(process.hProcess);
    }
    if (process.hThread) CloseHandle(process.hThread);
    if (process.hProcess) CloseHandle(process.hProcess);
    CloseHandle(job);
    return status;
}
