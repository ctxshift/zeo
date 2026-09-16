$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'setup-msvc.ps1')

# Synchronize both Windows PATH spellings that may coexist in Nushell.
$compilerEnvironment = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$compilerEnvironment['PATH'] = @($env:Path -split ';')
$compilerEnvironment['Path'] = $compilerEnvironment['PATH']
foreach ($name in @('INCLUDE', 'LIB', 'LIBPATH', 'VSCMD_ARG_TGT_ARCH')) {
    $value = [Environment]::GetEnvironmentVariable($name)
    if ($null -ne $value) { $compilerEnvironment[$name] = $value }
}
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$compilerEnvironment | ConvertTo-Json -Compress
