$ErrorActionPreference = 'Stop'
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
