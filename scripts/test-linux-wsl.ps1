$ErrorActionPreference = "Stop"

$distro = if ($env:ZEO_WSL_DISTRO) { $env:ZEO_WSL_DISTRO } else { "Ubuntu" }
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).ProviderPath
& wsl.exe --distribution $distro --cd $repo --exec sh scripts/test-linux.sh @args
exit $LASTEXITCODE
