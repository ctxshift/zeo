$ErrorActionPreference = 'Stop'

# Load the installed x64 MSVC environment when it has not already been configured.
$compiler = if ($env:CC) { $env:CC } else { 'cl' }
$compilerName = [IO.Path]::GetFileNameWithoutExtension($compiler)
if ($compilerName -in @('cl', 'clang-cl') -and
    ($env:VSCMD_ARG_TGT_ARCH -ne 'x64' -or !$env:INCLUDE -or !$env:LIB -or
        !(Get-Command $compiler -ErrorAction SilentlyContinue))) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere)) {
        throw 'Install Visual Studio C++ Build Tools or run in an x64 Developer PowerShell.'
    }
    $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or !$installation) { throw 'No Visual Studio x64 C++ toolchain found.' }
    $launch = Join-Path $installation 'Common7/Tools/Launch-VsDevShell.ps1'
    & $launch -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null
}
