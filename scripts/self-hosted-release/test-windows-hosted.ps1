param([Parameter(Mandatory)][string]$LogPath)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $LogPath) { throw 'The connectivity control log path must be fresh' }
$LogPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($LogPath)
Set-StrictMode -Version Latest
. "$PSScriptRoot/windows-hosted-probe.ps1"

$endpoints = @(
    @{ name = 'ipv4'; address = '127.0.0.1'; port = 12345 },
    @{ name = 'ipv6'; address = '::1'; port = 12346 }
)
$allowed = @($endpoints | ForEach-Object {
    $_ + @{ status = 'connected' }
})
$blocked = @($endpoints | ForEach-Object {
    $_ + @{ status = 'AccessDenied' }
})
Confirm-ReplayTcp $allowed $endpoints connected
Confirm-ReplayTcp $blocked $endpoints AccessDenied

function Assert-Rejected($observed, $expectedEndpoints, [string]$status) {
    try {
        Confirm-ReplayTcp $observed $expectedEndpoints $status
    } catch {
        return
    }
    throw 'Accepted invalid connectivity evidence'
}

Assert-Rejected @() $endpoints AccessDenied
Assert-Rejected @($blocked[0]) $endpoints AccessDenied
Assert-Rejected @($blocked[1], $blocked[0]) $endpoints AccessDenied
Assert-Rejected $allowed $endpoints AccessDenied
Assert-Rejected $blocked $endpoints connected
foreach ($status in 'timeout', 'ConnectionRefused', 'NetworkUnreachable', 'HostUnreachable') {
    $failure = @($endpoints | ForEach-Object { $_ + @{ status = $status } })
    Assert-Rejected $failure $endpoints AccessDenied
}
$blocked[0].port++
Assert-Rejected $blocked $endpoints AccessDenied

$sid = 'S-1-5-21-1-2-3-1001'
$valid = @{ sid = $sid; endpoints = @($endpoints | ForEach-Object { $_ + @{ status = 'AccessDenied' } }) }
$json = $valid | ConvertTo-Json -Depth 4 -Compress
[void](Confirm-ReplayWorkerReport $json $sid $endpoints AccessDenied)

function Assert-ReportRejected([string]$invalid) {
    try {
        [void](Confirm-ReplayWorkerReport $invalid $sid $endpoints AccessDenied)
    } catch {
        return
    }
    throw 'Accepted malformed worker connectivity report'
}

foreach ($badSid in 'true', 'null', '[]', ('["' + $sid + '"]'), '"other"') {
    Assert-ReportRejected ($json.Replace(('"' + $sid + '"'), $badSid))
}
foreach ($badStatus in 'true', 'false', 'null', '[]', '["AccessDenied"]') {
    Assert-ReportRejected ($json.Replace('"AccessDenied"', $badStatus))
}
foreach ($badPort in 'true', 'null', '[]', '12345.0', '"12345"', '[12345]') {
    Assert-ReportRejected ($json.Replace('12345', $badPort))
}
Assert-ReportRejected ($json.Replace('"ipv4"', '["ipv4"]'))
Assert-ReportRejected ($json.Replace('"127.0.0.1"', '["127.0.0.1"]'))
Assert-ReportRejected ('[' + $json + ']')
$report = $json | ConvertFrom-Json
$report.PSObject.Properties.Remove('sid')
Assert-ReportRejected ($report | ConvertTo-Json -Depth 4 -Compress)
$report.endpoints[0].PSObject.Properties.Remove('status')
$report | Add-Member -NotePropertyName sid -NotePropertyValue $sid
Assert-ReportRejected ($report | ConvertTo-Json -Depth 4 -Compress)
$report.PSObject.Properties.Remove('endpoints')
Assert-ReportRejected ($report | ConvertTo-Json -Depth 4 -Compress)

$rows = @(
    'before-policy agent connected'
    'before-policy worker-child connected'
    'before-replay agent connected'
    'before-replay worker-child AccessDenied'
    'after-replay agent connected'
    'after-replay worker-child AccessDenied'
    'after-policy worker-child connected'
)
foreach ($row in $rows) {
    $phase, $identity, $status = $row.Split(' ')
    $observed = @($endpoints | ForEach-Object { $_ + @{ status = $status } })
    Add-ReplayNetworkRecord $LogPath $phase $identity $observed
}
$bytes = [IO.File]::ReadAllBytes($LogPath)
Confirm-ReplayNetworkLog $bytes $endpoints
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$log = $utf8.GetString($bytes)

function Assert-LogRejected([byte[]]$bytes) {
    try {
        Confirm-ReplayNetworkLog $bytes $endpoints
    } catch {
        return
    }
    throw 'Accepted malformed connectivity log'
}
Assert-LogRejected ([byte[]](239, 187, 191) + $utf8.GetBytes($log))
Assert-LogRejected ([byte[]](255) + $utf8.GetBytes($log))
Assert-LogRejected ($utf8.GetBytes($log.TrimEnd()))
Assert-LogRejected ($utf8.GetBytes($log.Replace('"worker-child"', 'true')))
Assert-LogRejected ($utf8.GetBytes($log.Replace('before-policy', 'after-replay')))
