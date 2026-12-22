param(
    [Parameter(Mandatory)][ValidateSet('before-policy', 'before-replay', 'replay', 'after-replay',
        'after-policy')][string]$Phase,
    [switch]$Descendant
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot/windows-hosted-probe.ps1"

$work = Join-Path $PSScriptRoot work
$log = Join-Path $work "$Phase.log"
try {
    $config = Get-Content -Raw -LiteralPath "$PSScriptRoot/worker.json" | ConvertFrom-Json
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    if ($identity.User.Value -cne $config.sid -or $identity.Groups.Value -contains 'S-1-5-32-544') {
        throw 'The replay must run as the dedicated standard user'
    }
    Set-Location -LiteralPath $PSScriptRoot
    $env:TEMP = $work
    $env:TMP = $work
    if ($Phase -ne 'replay') {
        if ($Descendant) {
            $report = @{ sid = $identity.User.Value; endpoints = @(Test-ReplayTcp $config.endpoints) }
            $report | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 -LiteralPath "$work/$Phase.json"
        } else {
            $shell = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
            & $shell -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Phase $Phase -Descendant
            if ($LASTEXITCODE -ne 0) { throw "Connectivity probe exited $LASTEXITCODE" }
        }
        exit 0
    }

    foreach ($variable in $config.toolchain.PSObject.Properties) {
        [Environment]::SetEnvironmentVariable($variable.Name, $variable.Value)
    }
    # Windows PowerShell can report native stderr as a nonterminating error.
    try {
        $ErrorActionPreference = 'Continue'
        & $config.cmake '-DZEO_WINDOWS_HOSTED_AUDIT=ON' "-DZEO_ARCHIVE=$PSScriptRoot/input/source.tar" `
            "-DZEO_SHA256=$($config.archiveSha256)" "-DZEO_HOST=$($config.zeoHost)" `
            "-DZEO_REVISION=$($config.revision)" "-DZEO_WORK=$work/replay" "-DZEO_NINJA=$($config.ninja)" `
            "-DZEO_LEAN_ARCHIVE=$PSScriptRoot/input/lean.zip" -P "$PSScriptRoot/kit/release/qualify.cmake" *> $log
        $replayExit = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = 'Stop'
    }
    if ($replayExit -ne 0) { throw "Audited replay exited $replayExit" }
    exit 0
} catch {
    $failure = $_
    try {
        $failure | Out-String | Add-Content -LiteralPath $log
    } catch {
        Write-Warning "Writing the replay log failed ($($_.Exception.Message))" -WarningAction Continue
        Write-Error -ErrorRecord $failure -ErrorAction Continue
    }
    exit 1
}
