$ErrorActionPreference = "Stop"

$distro = if ($env:ZEO_WSL_DISTRO) { $env:ZEO_WSL_DISTRO } else { "Ubuntu" }
$repoWin = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$repoWsl = [regex]::Replace($repoWin, '^([A-Za-z]):', { param($m) '/mnt/' + $m.Groups[1].Value.ToLower() }) -replace '\\', '/'

$escapedArgs = ($args | ForEach-Object { "'" + ($_ -replace "'", "'\\''") + "'" }) -join ' '
$cmd = "export PATH=""`$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin""; export CARGO_TARGET_DIR=""`${CARGO_TARGET_DIR:-/tmp/zeo-target}""; cd '$repoWsl' && cargo test --locked $escapedArgs"

& wsl -d $distro -e bash -lc $cmd
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}
