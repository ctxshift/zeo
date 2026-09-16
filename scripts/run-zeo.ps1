$ErrorActionPreference = 'Stop'

$source = Get-Item -LiteralPath $env:usage_file
if ($source.PSIsContainer) { throw 'Expected a Zeo source file.' }
$root = Split-Path -Parent $PSScriptRoot
$outputDirectory = Join-Path $root 'build/run'
$executable = Join-Path $outputDirectory 'program.exe'

. (Join-Path $PSScriptRoot 'setup-msvc.ps1')

New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
& cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml') --target-dir (Join-Path $root 'target')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& (Join-Path $root 'target/release/zeo.exe') build $source.FullName -o $executable --profile $env:usage_profile --runtime-checks on
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $executable
exit $LASTEXITCODE
