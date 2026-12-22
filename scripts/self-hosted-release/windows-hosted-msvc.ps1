function Copy-HostedMsvc([string]$compiler, [string]$destination) {
    $source = Split-Path -Parent $compiler
    $staged = New-Item -ItemType Directory -Path $destination -ErrorAction Stop
    Get-ChildItem -LiteralPath $source -Force |
        Where-Object { $_.Name -notin 'vctip.exe', 'vctip.exe.config' } |
        ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $staged.FullName -Recurse -ErrorAction Stop }
    Join-Path $staged.FullName 'cl.exe'
}
