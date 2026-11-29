$ErrorActionPreference = 'Stop'

$revision = 'aa4647fad575d01a874aaaadcdbe8e6a40e072f5'
$files = @{
    'LICENSE' = '8B58C446121A109CCF32EDC094BBA3010A3D85E4EE3702950DB55E4D3E87736C'
    'lz4.c'   = '2E58F124F1032F15AECC99772B7DE624C4289245729FA5403506F00B06A54937'
    'lz4.h'   = 'C204CAAD0638A12C9CE80831094EC8FFFB34AA57E74307067B08FC9452FC2611'
}
$destination = Join-Path $PSScriptRoot 'src/vendor/lz4'
New-Item -ItemType Directory -Force $destination | Out-Null
foreach ($name in $files.Keys) {
    $path = Join-Path $destination $name
    if ((Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path).Hash -eq $files[$name]) {
        continue
    }
    $download = Join-Path $destination ".$name.$PID.download"
    try {
        $url = "https://raw.githubusercontent.com/lz4/lz4/$revision/lib/$name"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $download
        if ((Get-FileHash -LiteralPath $download).Hash -ne $files[$name]) {
            throw "SHA-256 mismatch for $name"
        }
        Move-Item -Force -LiteralPath $download -Destination $path
    } finally {
        if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download }
    }
}
