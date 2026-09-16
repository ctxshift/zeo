$ErrorActionPreference = 'Stop'

$source = Get-Item -LiteralPath $env:usage_file
if ($source.PSIsContainer) { throw 'Expected a Zeo source file.' }
$root = Split-Path -Parent $PSScriptRoot
$outputDirectory = Join-Path $root 'build/run'
$executable = Join-Path $outputDirectory 'program.exe'

# Load the installed x64 MSVC environment when it has not already been configured.
$compilerName = if ($env:CC) { [IO.Path]::GetFileNameWithoutExtension($env:CC) } else { 'cl' }
if ($compilerName -in @('cl', 'clang-cl') -and
    ($env:VSCMD_ARG_TGT_ARCH -ne 'x64' -or !$env:INCLUDE -or !$env:LIB)) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere)) {
        throw 'Install Visual Studio C++ Build Tools or run in an x64 Developer PowerShell.'
    }
    $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or !$installation) { throw 'No Visual Studio x64 C++ toolchain found.' }
    $launch = Join-Path $installation 'Common7/Tools/Launch-VsDevShell.ps1'
    & $launch -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null
}

New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
& cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml') --target-dir (Join-Path $root 'target')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& (Join-Path $root 'target/release/zeo.exe') build $source.FullName -o $executable --profile $env:usage_profile --runtime-checks on
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $executable
exit $LASTEXITCODE
