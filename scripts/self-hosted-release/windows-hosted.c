#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <initguid.h>
#include <fwpmu.h>
#include <sddl.h>
#include <wchar.h>

static const GUID * const policy_layers[] = {
    &FWPM_LAYER_ALE_AUTH_CONNECT_V4, &FWPM_LAYER_ALE_AUTH_CONNECT_V6,
    &FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, &FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6
};

struct network_policy {
    HANDLE engine;
    GUID filters[ARRAYSIZE(policy_layers)];
    BOOL cleanup_pending;
};

__declspec(dllexport) DWORD DenyNetwork(const wchar_t *sid, struct network_policy **result) {
    FWPM_SESSION0 session = {0};
    session.displayData.name = L"Zeo hosted distribution qualification";
    HANDLE engine = NULL;
    DWORD status = FwpmEngineOpen0(NULL, RPC_C_AUTHN_WINNT, NULL, &session, &engine);
    if (status != ERROR_SUCCESS) return status;
    struct network_policy *policy = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*policy));
    if (policy == NULL) {
        FwpmEngineClose0(engine);
        return ERROR_OUTOFMEMORY;
    }
    policy->engine = engine;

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

    FWPM_FILTER0 filter = {0};
    filter.displayData.name = L"Deny IP traffic for the Zeo replay account";
    // Keep this SID-bound block installed if the controller dies before confirming cleanup.
    filter.flags = FWPM_FILTER_FLAG_PERSISTENT;
    filter.subLayerKey = FWPM_SUBLAYER_UNIVERSAL;
    filter.numFilterConditions = 1;
    filter.filterCondition = &condition;
    filter.action.type = FWP_ACTION_BLOCK;

    if (status == ERROR_SUCCESS) status = FwpmTransactionBegin0(engine, 0);
    for (size_t i = 0; status == ERROR_SUCCESS && i < ARRAYSIZE(policy_layers); ++i) {
        RPC_STATUS generated = UuidCreate(&policy->filters[i]);
        if (generated != RPC_S_OK && generated != RPC_S_UUID_LOCAL_ONLY) {
            status = (DWORD)generated;
            break;
        }
        filter.filterKey = policy->filters[i];
        filter.layerKey = *policy_layers[i];
        status = FwpmFilterAdd0(engine, &filter, NULL, NULL);
    }
    if (status == ERROR_SUCCESS) status = FwpmTransactionCommit0(engine);
    LocalFree(descriptor);
    if (status != ERROR_SUCCESS) {
        FwpmEngineClose0(engine);
        HeapFree(GetProcessHeap(), 0, policy);
        return status;
    }
    *result = policy;
    return ERROR_SUCCESS;
}

__declspec(dllexport) DWORD RemoveNetworkPolicy(struct network_policy *policy) {
    if (policy->cleanup_pending) return ERROR_BUSY;

    HANDLE engine = policy->engine;
    DWORD status = FwpmTransactionBegin0(engine, 0);
    if (status == ERROR_SUCCESS) {
        for (size_t i = 0; status == ERROR_SUCCESS && i < ARRAYSIZE(policy->filters); ++i) {
            status = FwpmFilterDeleteByKey0(engine, &policy->filters[i]);
        }
        if (status == ERROR_SUCCESS) status = FwpmTransactionCommit0(engine);
    }
    // Closing the engine aborts any open transaction without dropping the persistent rules.
    FwpmEngineClose0(engine);
    HeapFree(GetProcessHeap(), 0, policy);
    return status;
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

static DWORD confirm_worker_cleanup(struct network_policy *policy, HANDLE target,
                                    DWORD (*stop)(HANDLE), DWORD *first_error) {
    *first_error = stop(target);
    DWORD final_error = *first_error;
    if (final_error != ERROR_SUCCESS) final_error = stop(target);
    if (policy) policy->cleanup_pending = final_error != ERROR_SUCCESS;
    return final_error;
}

__declspec(dllexport) DWORD RunWorker(struct network_policy *policy, const wchar_t *user, const wchar_t *password,
                                      const wchar_t *shell, wchar_t *command,
                                      const wchar_t *directory, DWORD timeout, DWORD *exit_code,
                                      DWORD *first_cleanup_error, DWORD *final_cleanup_error) {
    *first_cleanup_error = ERROR_SUCCESS;
    *final_cleanup_error = ERROR_SUCCESS;
    if (policy && policy->cleanup_pending) {
        *final_cleanup_error = ERROR_BUSY;
        return ERROR_BUSY;
    }
    HANDLE job = CreateJobObjectW(NULL, NULL);
    if (job == NULL) return GetLastError();

    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    STARTUPINFOW startup = {0};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process = {0};
    DWORD status = ERROR_SUCCESS;
    BOOL assigned = FALSE;
    if (policy) policy->cleanup_pending = TRUE;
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
    if (process.hProcess) {
        *final_cleanup_error = confirm_worker_cleanup(policy, assigned ? job : process.hProcess,
            assigned ? stop_job : stop_suspended_worker, first_cleanup_error);
    } else if (policy) {
        policy->cleanup_pending = FALSE;
    }
    if (process.hThread) CloseHandle(process.hThread);
    if (process.hProcess) CloseHandle(process.hProcess);
    CloseHandle(job);
    return status;
}
