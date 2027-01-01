param([Parameter(Mandatory)][ValidateSet('x86_64', 'aarch64')][string]$Arch)

$ErrorActionPreference = 'Stop'
$sha256 = @{
  aarch64 = '9703cceafb5a0efd6c8720c9b6d35a0d0858079cd2175229e7fa4b922f3d8822'
  x86_64 = '8fb91cdc44fcbbdcf6b3ffd0a1f9859abd14a3c3aae4423c2b6d4a4f90bf0095'
}
$version = '23.1.2'
$name = "clang+llvm-$version-$Arch-pc-windows-msvc"
$archive = Join-Path $env:RUNNER_TEMP "$name.tar.xz"
curl.exe --fail --location --retry 3 --output $archive "https://github.com/llvm/llvm-project/releases/download/llvmorg-$version/$name.tar.xz"
if ($LASTEXITCODE -ne 0) { throw "LLVM setup failed with exit $LASTEXITCODE" }
if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $sha256[$Arch]) {
  throw 'LLVM archive SHA-256 mismatch'
}
tar.exe -xf $archive -C $env:RUNNER_TEMP
if ($LASTEXITCODE -ne 0) { throw "LLVM setup failed with exit $LASTEXITCODE" }
$llvm = Join-Path $env:RUNNER_TEMP "$name/bin"
if (!(Test-Path (Join-Path $llvm 'libclang.dll'))) {
  throw 'Native LLVM libclang is required for the interop tests'
}
$env:LIBCLANG_PATH = $llvm
