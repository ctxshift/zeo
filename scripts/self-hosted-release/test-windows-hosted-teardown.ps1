$ErrorActionPreference = 'Stop'
$WarningPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot/windows-hosted-teardown.ps1"

# The controller is never loaded. This test type cannot call WFP.
Add-Type -TypeDefinition @'
using System;
public static class ZeoHostedWindows {
    public static int Removals;
    public static uint RemoveNetworkPolicy(IntPtr policy) {
        Removals++;
        return 1722;
    }
}
'@

function Remove-LocalUser($SID) {
    Write-Error 'mock account removal' # Exercise a nonterminating cmdlet error.
}

$password = [pscustomobject]@{}
$password | Add-Member -MemberType ScriptMethod -Name Dispose -Value { throw 'mock password disposal' }
$firstListener = [pscustomobject]@{}
$firstListener | Add-Member -MemberType ScriptMethod -Name Stop -Value { throw 'mock IPv4 listener stop' }
$secondListener = [pscustomobject]@{}
$secondListener | Add-Member -MemberType ScriptMethod -Name Stop -Value { throw 'mock IPv6 listener stop' }
$listeners = @($firstListener, $secondListener)
$account = @{ SID = 'mock' }

foreach ($finalCleanup in 5, 0) {
    [ZeoHostedWindows]::Removals = 0
    $message = "Hosted worker replay failed (Windows status 0, exit 0, cleanup first 1460, final $finalCleanup)"
    $observed = @(& {
        try {
            $primaryFailed = $false
            try {
                Invoke-HostedWithTeardown { throw $message } 'Clearing the replay credential buffer' {
                    throw 'mock credential buffer release'
                }
            } catch {
                $primaryFailed = $true
                throw
            } finally {
                Complete-HostedReplay ([IntPtr]1) ($finalCleanup -eq 0) $password $listeners $account $primaryFailed
            }
        } catch {
            $_
        }
    } 3>&1)

    $errors = @($observed | Where-Object { $_ -is [Management.Automation.ErrorRecord] })
    $warnings = @($observed | Where-Object { $_ -is [Management.Automation.WarningRecord] })
    if ($errors.Count -ne 1 -or $errors[0].Exception.Message -cne $message -or $warnings.Count -ne 6) {
        throw "Teardown replaced the worker error or lost diagnostics for final cleanup $finalCleanup"
    }
    foreach ($warning in 'credential buffer', 'password disposal', 'IPv4 listener', 'IPv6 listener', 'account removal') {
        if (!($warnings.Message -match [regex]::Escape($warning))) {
            throw "Missing secondary teardown warning for $warning"
        }
    }
    if ($finalCleanup -eq 0) {
        if ([ZeoHostedWindows]::Removals -ne 1 -or !($warnings.Message -match 'Windows status 1722')) {
            throw 'Confirmed cleanup did not attempt filter removal and report its failure'
        }
    } elseif ([ZeoHostedWindows]::Removals -ne 0 -or !($warnings.Message -match 'termination was unconfirmed')) {
        throw 'Unconfirmed cleanup attempted to remove the network block'
    }
}

$observed = $null
try {
    Complete-HostedReplay ([IntPtr]::Zero) $true $null @() $account $false
} catch {
    $observed = $_.Exception.Message
}
if ($observed -notmatch 'mock account removal') { throw 'A standalone teardown failure must fail the replay' }

[ZeoHostedWindows]::Removals = 0
$observed = $null
try {
    Complete-HostedReplay ([IntPtr]1) $false $null @() $null $false
} catch {
    $observed = $_.Exception.Message
}
if ($observed -notmatch 'termination was unconfirmed' -or [ZeoHostedWindows]::Removals -ne 0) {
    throw 'Unconfirmed termination must block standalone teardown and retain the filters'
}

$observed = $null
try {
    Invoke-HostedWithTeardown {} 'Clearing the replay credential buffer' { throw 'mock buffer release' }
} catch {
    $observed = $_.Exception.Message
}
if ($observed -notmatch 'mock buffer release') { throw 'A standalone credential cleanup failure must fail the replay' }

$observed = Invoke-HostedWithTeardown { 'worker result' } 'Clearing the replay credential buffer' {}
if ($observed -cne 'worker result') { throw 'Normal worker completion lost its result' }
'Hosted teardown controls passed'
