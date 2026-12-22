param(
    [Parameter(Mandatory)][ValidateSet('windows-x64', 'windows-arm64')][string]$ZeoHost,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$ArchiveSha256,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$Revision,
    [Parameter(Mandatory)][string]$Root
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    $env:RUNNER_OS -cne 'Windows') {
    throw 'Windows process isolation is reserved for ephemeral GitHub-hosted Windows runners'
}
$architecture = if ($ZeoHost -eq 'windows-arm64') { 'Arm64' } else { 'X64' }
if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne $architecture -or
    [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne $architecture -or
    $env:VSCMD_ARG_TGT_ARCH -ne $architecture) {
    throw "Expected a native $architecture controller and developer shell"
}
$administrator = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (!$administrator.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'The hosted controller requires administrative access to WFP and local users'
}
. "$PSScriptRoot/windows-hosted-probe.ps1"

$Root = (Resolve-Path -LiteralPath $Root).Path
$archive = "$Root/input/source.tar"
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $ArchiveSha256) {
    throw 'Distribution archive SHA-256 mismatch'
}
$evidence = New-Item -ItemType Directory -Path "$Root/host-evidence"
$kit = New-Item -ItemType Directory -Path "$Root/kit"
$work = New-Item -ItemType Directory -Path "$Root/work"

function Invoke-Checked([string]$program, [string[]]$arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "$program exited $LASTEXITCODE" }
}
$chocolatey = if ($env:ChocolateyInstall) { $env:ChocolateyInstall } else {
    Join-Path $env:ProgramData 'chocolatey'
}
$shimDirectory = [IO.Path]::GetFullPath((Join-Path $chocolatey 'bin'))
function Find-Tool([string]$name) {
    $tool = Get-Command $name -CommandType Application -All |
        Where-Object { (Split-Path $_.Source) -ne $shimDirectory } | Select-Object -First 1
    if (!$tool) { throw "Missing direct native tool $name outside the Chocolatey shim directory" }
    $tool.Source
}

$cmake = Find-Tool cmake.exe
$cc = Find-Tool cl.exe
$system = Join-Path $env:SystemRoot System32
$vsNinja = if ($env:VSINSTALLDIR) {
    Join-Path $env:VSINSTALLDIR 'Common7/IDE/CommonExtensions/Microsoft/CMake/Ninja/ninja.exe'
}
$packagedNinja = Join-Path $chocolatey 'lib/ninja/tools/ninja.exe'
$ninja = if ($vsNinja -and (Test-Path -LiteralPath $vsNinja -PathType Leaf)) {
    $vsNinja
} elseif (Test-Path -LiteralPath $packagedNinja -PathType Leaf) {
    $packagedNinja
} else {
    Find-Tool ninja.exe
}
$toolDirectories = @($cmake, $cc, $ninja, (Find-Tool rc.exe), (Find-Tool mt.exe)) |
    ForEach-Object { Split-Path $_ } | Select-Object -Unique
$toolchain = @{ PATH = (@($toolDirectories) + $system) -join ';' }
foreach ($name in 'INCLUDE', 'LIB', 'LIBPATH', 'WINDOWSSDKDIR', 'WINDOWSSDKVERSION',
    'VCTOOLSVERSION', 'VSCMD_ARG_TGT_ARCH') {
    $toolchain[$name] = [Environment]::GetEnvironmentVariable($name)
}

Invoke-Checked "$system/tar.exe" @('-xf', $archive, '-C', $kit.FullName, 'release')
$pins = Get-Content -Raw -LiteralPath "$($kit.FullName)/release/lean.json" | ConvertFrom-Json
$leanSha256 = $pins.$ZeoHost.sha256
$lean = "$Root/input/lean.zip"
Invoke-Checked "$system/curl.exe" @('--fail', '--silent', '--show-error', '--location',
    '--proto', '=https', '--proto-redir', '=https', '--connect-timeout', '15', '--max-time', '180',
    '--retry', '2', '--retry-max-time', '240', '--stderr', "$evidence/lean-download.stderr", '--output', $lean,
    'https://github.com/leanprover/lean4/releases/download/v4.24.0/lean-4.24.0-windows.zip')
if ((Get-FileHash -LiteralPath $lean -Algorithm SHA256).Hash -ne $leanSha256) {
    throw 'Lean archive SHA-256 mismatch'
}

Copy-Item -LiteralPath "$PSScriptRoot/windows-hosted-worker.ps1", "$PSScriptRoot/windows-hosted-probe.ps1" -Destination $Root
$dll = "$evidence/windows-hosted.dll"
Push-Location $evidence
try {
    Invoke-Checked $cc @('/nologo', '/W4', '/WX', '/MT', '/LD', "$PSScriptRoot/windows-hosted.c",
        "/Fe:$dll", '/link', 'fwpuclnt.lib', 'advapi32.lib', 'rpcrt4.lib')
} finally {
    Pop-Location
}
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class ZeoHostedWindows {
    [DllImport(@"$dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    public static extern uint DenyNetwork(string sid, out IntPtr policy);
    [DllImport(@"$dll", ExactSpelling = true)]
    public static extern uint RemoveNetworkPolicy(IntPtr policy);
    [DllImport(@"$dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    public static extern uint RunWorker(IntPtr policy, string account, IntPtr password, string shell,
        StringBuilder command, string directory, uint timeout, out uint exitCode,
        out uint firstCleanupError, out uint finalCleanupError);
}
"@

$shell = "$system/WindowsPowerShell/v1.0/powershell.exe"
$networkLog = "$evidence/network-controls.jsonl"
function Confirm-Agent([string]$phase) {
    $observed = @(Test-ReplayTcp $endpoints)
    Add-ReplayNetworkRecord $networkLog $phase agent $observed
    Confirm-ReplayTcp $observed $endpoints connected
}
function Invoke-Worker([string]$phase, [uint32]$timeout, [string]$expectedConnectivity) {
    $line = [Text.StringBuilder]::new("powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File windows-hosted-worker.ps1 -Phase $phase")
    $secret = [Runtime.InteropServices.Marshal]::SecureStringToCoTaskMemUnicode($password)
    try {
        [uint32]$exitCode = 0
        [uint32]$firstCleanupError = 0
        [uint32]$finalCleanupError = 0
        $workerCleanup.confirmed = $false
        $status = [ZeoHostedWindows]::RunWorker($policy, $account.Name, $secret, $shell, $line, $Root, $timeout,
            [ref]$exitCode, [ref]$firstCleanupError, [ref]$finalCleanupError)
        $workerCleanup.confirmed = $finalCleanupError -eq 0
    } finally {
        [Runtime.InteropServices.Marshal]::ZeroFreeCoTaskMemUnicode($secret)
    }
    if ($status -ne 0 -or $exitCode -ne 0 -or $firstCleanupError -ne 0 -or $finalCleanupError -ne 0) {
        throw "Hosted worker $phase failed (Windows status $status, exit $exitCode, cleanup first $firstCleanupError, final $finalCleanupError)"
    }
    if ($expectedConnectivity) {
        $json = Get-Content -Raw -LiteralPath "$work/$phase.json"
        $report = Confirm-ReplayWorkerReport $json $account.SID.Value $endpoints $expectedConnectivity
        Add-ReplayNetworkRecord $networkLog $phase worker-child $report.endpoints
    }
}

$ipv4 = [Net.Dns]::GetHostAddresses('github.com') |
    Where-Object AddressFamily -eq InterNetwork | Select-Object -First 1
if (!$ipv4) { throw 'No IPv4 address for the external TCP connectivity control' }
$listeners = @()
$account = $null
$policy = [IntPtr]::Zero
$workerCleanup = @{ confirmed = $true }
$password = $null
try {
    $endpoints = @(@{ name = 'external-ipv4'; address = $ipv4.ToString(); port = 443 })
    foreach ($address in [Net.IPAddress]::Loopback, [Net.IPAddress]::IPv6Loopback) {
        $listener = [Net.Sockets.TcpListener]::new($address, 0)
        $listeners += $listener
        $listener.Start(16)
        $endpoints += @{
            name = "loopback-$($address.AddressFamily)"
            address = $address.ToString()
            port = $listener.LocalEndpoint.Port
        }
    }

    $random = New-Object byte[] 32
    $generator = [Security.Cryptography.RandomNumberGenerator]::Create()
    try {
        $generator.GetBytes($random)
        $password = ConvertTo-SecureString -AsPlainText -Force ("Aa0!" + [Convert]::ToBase64String($random))
    } finally {
        [Array]::Clear($random, 0, $random.Length)
        $generator.Dispose()
    }
    $accountName = 'zeo' + [Guid]::NewGuid().ToString('N').Substring(0, 16)
    $account = New-LocalUser -Name $accountName -Password $password -AccountNeverExpires
    $users = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')
    if (-not (Get-LocalGroupMember -SID $users | Where-Object SID -eq $account.SID)) {
        Add-LocalGroupMember -SID $users -Member $account
    }
    $sid = $account.SID.Value
    Invoke-Checked "$system/icacls.exe" @($Root, '/grant', "*${sid}:(OI)(CI)(RX)")
    Invoke-Checked "$system/icacls.exe" @($work.FullName, '/grant', "*${sid}:(OI)(CI)(M)")
    @{
        sid = $sid; endpoints = $endpoints; toolchain = $toolchain; cmake = $cmake; ninja = $ninja
        archiveSha256 = $ArchiveSha256.ToLowerInvariant(); zeoHost = $ZeoHost; revision = $Revision
    } | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 -LiteralPath "$Root/worker.json"

    Confirm-Agent 'before-policy'
    Invoke-Worker 'before-policy' 60000 connected
    $status = [ZeoHostedWindows]::DenyNetwork($sid, [ref]$policy)
    if ($status -ne 0 -or $policy -eq [IntPtr]::Zero) { throw "WFP installation failed ($status)" }

    Confirm-Agent 'before-replay'
    Invoke-Worker 'before-replay' 60000 AccessDenied
    Invoke-Worker 'replay' 6600000
    Confirm-Agent 'after-replay'
    Invoke-Worker 'after-replay' 60000 AccessDenied
    $status = [ZeoHostedWindows]::RemoveNetworkPolicy($policy)
    $policy = [IntPtr]::Zero
    if ($status -ne 0) { throw "Removing the WFP filters failed ($status)" }
    Invoke-Worker 'after-policy' 60000 connected
} finally {
    if ($policy -ne [IntPtr]::Zero) {
        if ($workerCleanup.confirmed) {
            $status = [ZeoHostedWindows]::RemoveNetworkPolicy($policy)
            if ($status -ne 0) { Write-Warning "The WFP block remains installed after removal failed ($status)" }
        } else {
            Write-Warning 'The WFP block remains installed because worker termination was unconfirmed'
        }
    }
    if ($password) { $password.Dispose() }
    foreach ($listener in $listeners) { $listener.Stop() }
    if ($account) { Remove-LocalUser -SID $account.SID }
}

$workerReceipt = "$work/replay/evidence/result.txt"
$archiveHash = $ArchiveSha256.ToLowerInvariant()
$expected = @(
    'result=audited', "revision=$Revision", "host=$ZeoHost", "archive_sha256=$archiveHash",
    "lean_sha256=$leanSha256", 'interpreter_controls=direct,indirect,bundled',
    'network=pending-hosted-windows-controls'
)
if (((Get-Content -LiteralPath $workerReceipt) -join "`n") -cne ($expected -join "`n")) {
    throw 'The audited worker receipt is missing or does not match the hosted inputs'
}
Confirm-ReplayNetworkLog ([IO.File]::ReadAllBytes($networkLog)) $endpoints
$networkHash = (Get-FileHash -LiteralPath $networkLog -Algorithm SHA256).Hash.ToLowerInvariant()
$workerHash = (Get-FileHash -LiteralPath $workerReceipt -Algorithm SHA256).Hash.ToLowerInvariant()
@(
    'result=qualified', "revision=$Revision", "host=$ZeoHost", "archive_sha256=$archiveHash",
    "lean_sha256=$leanSha256", 'interpreter_controls=direct,indirect,bundled',
    'network=hosted-windows-wfp-user', "network_controls_sha256=$networkHash",
    "worker_receipt_sha256=$workerHash"
) | Set-Content -Encoding Ascii -LiteralPath "$evidence/result.txt"
