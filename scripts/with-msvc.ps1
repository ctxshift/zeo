$ErrorActionPreference = 'Stop'
if ($args.Count -eq 0) { throw 'Expected a command to run in the compiler environment.' }
$command = $args[0]
$commandArguments = @($args | Select-Object -Skip 1)
. (Join-Path $PSScriptRoot 'setup-msvc.ps1')
& $command @commandArguments
exit $LASTEXITCODE
