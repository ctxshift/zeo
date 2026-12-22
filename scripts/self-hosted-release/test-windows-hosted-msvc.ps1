param([Parameter(Mandatory)][string]$Work)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot/windows-hosted-msvc.ps1"

$fixture = New-Item -ItemType Directory -Path "$Work/source/1033"
$source = $fixture.Parent.FullName
Set-Content -LiteralPath "$source/cl.exe" -Value 'compiler'
Set-Content -LiteralPath "$source/1033/clui.dll" -Value 'localized compiler resources'
Set-Content -LiteralPath "$source/VCTIP.EXE" -Value 'telemetry uploader'
Set-Content -LiteralPath "$source/vctip.exe.config" -Value 'telemetry configuration'

$cc = Copy-HostedMsvc "$source/cl.exe" "$Work/msvc"
$bin = Split-Path -Parent $cc
if ((Get-Content -LiteralPath $cc) -cne 'compiler' -or
    (Get-Content -LiteralPath "$bin/1033/clui.dll") -cne 'localized compiler resources' -or
    !(Test-Path -LiteralPath "$source/VCTIP.EXE") -or
    (Get-ChildItem -LiteralPath $bin -Filter 'vctip*')) {
    throw 'The replay MSVC copy must preserve compiler resources and exclude the telemetry uploader'
}
'Hosted MSVC staging controls passed'
