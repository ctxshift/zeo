function Invoke-HostedTeardownAction([Collections.Generic.List[string]]$failures,
    [string]$operation, [scriptblock]$action) {
    try {
        $ErrorActionPreference = 'Stop'
        & $action
    } catch {
        $failures.Add("$operation failed ($($_.Exception.Message))")
    }
}

function Report-HostedTeardown([Collections.Generic.List[string]]$failures, [bool]$primaryFailed) {
    if (!$failures.Count) { return }
    if (!$primaryFailed) {
        throw ("Hosted Windows teardown failed" + [Environment]::NewLine + ($failures -join [Environment]::NewLine))
    }
    foreach ($failure in $failures) {
        Write-Warning $failure -WarningAction Continue
    }
}

function Invoke-HostedWithTeardown([scriptblock]$action, [string]$operation, [scriptblock]$teardown) {
    $failed = $false
    try {
        & $action
    } catch {
        $failed = $true
        throw
    } finally {
        $failures = [Collections.Generic.List[string]]::new()
        Invoke-HostedTeardownAction $failures $operation $teardown
        Report-HostedTeardown $failures $failed
    }
}

function Complete-HostedReplay([IntPtr]$policy, [bool]$cleanupConfirmed, $password, $listeners, $account,
    [bool]$primaryFailed) {
    $failures = [Collections.Generic.List[string]]::new()
    if ($policy -ne [IntPtr]::Zero) {
        if ($cleanupConfirmed) {
            Invoke-HostedTeardownAction $failures 'Removing the WFP filters' {
                $status = [ZeoHostedWindows]::RemoveNetworkPolicy($policy)
                if ($status -ne 0) { throw "The WFP block remains installed, Windows status $status" }
            }
        } else {
            $failures.Add('The WFP block remains installed because worker termination was unconfirmed')
        }
    }
    if ($password) {
        Invoke-HostedTeardownAction $failures 'Disposing the replay password' { $password.Dispose() }
    }
    foreach ($listener in $listeners) {
        Invoke-HostedTeardownAction $failures 'Stopping a connectivity listener' { $listener.Stop() }
    }
    if ($account) {
        Invoke-HostedTeardownAction $failures 'Removing the replay account' { Remove-LocalUser -SID $account.SID }
    }
    Report-HostedTeardown $failures $primaryFailed
}
