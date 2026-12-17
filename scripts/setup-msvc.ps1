$ErrorActionPreference = 'Stop'

# Load the native MSVC environment when it has not already been configured.
$arm64 = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64'
$targetArch = if ($arm64) { 'arm64' } else { 'x64' }
$shellArch = if ($arm64) { 'arm64' } else { 'amd64' }
$component = if ($arm64) {
    'Microsoft.VisualStudio.Component.VC.Tools.ARM64'
} else {
    'Microsoft.VisualStudio.Component.VC.Tools.x86.x64'
}
$compiler = if ($env:CC) { $env:CC } else { 'cl' }
$compilerName = [IO.Path]::GetFileNameWithoutExtension($compiler.Replace('"', ''))
if ($compilerName -in @('cl', 'clang-cl') -and
    ($env:VSCMD_ARG_TGT_ARCH -ne $targetArch -or !$env:INCLUDE -or !$env:LIB -or
        !(Get-Command $compiler -ErrorAction SilentlyContinue))) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere)) {
        throw "Install Visual Studio C++ Build Tools or run in a $targetArch Developer PowerShell."
    }
    $installation = & $vswhere -latest -products '*' -requires $component -property installationPath
    if ($LASTEXITCODE -ne 0 -or !$installation) { throw "No Visual Studio $targetArch C++ toolchain found." }
    $launch = Join-Path $installation 'Common7/Tools/Launch-VsDevShell.ps1'
    & $launch -Arch $shellArch -HostArch $shellArch -SkipAutomaticLocation | Out-Null
}
