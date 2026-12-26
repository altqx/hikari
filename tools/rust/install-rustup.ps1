# Installs rustup from the pinned rustup-init when none is on PATH or in $env:CARGO_HOME\bin, then the toolchain
# rust-toolchain.toml pins, with its components and targets. Prints the bin folder to put on PATH.
# An existing rustup is used as it is, so one with self-update off works too.
#
#   pwsh tools/rust/install-rustup.ps1
$ErrorActionPreference = 'Stop'

$RustupVersion = '1.29.3'
$RustupInitSha256X64 = '38027d51d69a5d05493627a0634dbea52d6cd793c8f072d2373d3f4163eec7db'
$RustupInitSha256Arm64 = '407e0d72f81d26a01f9d032b8317908cbb2917ba22765474b682b41390792ad9'

$root = Resolve-Path (Join-Path $PSScriptRoot '../..')
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:PATH = "$cargoHome\bin;$env:PATH"

if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    $isArm64 = ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') -or ($env:PROCESSOR_ARCHITEW6432 -eq 'ARM64')
    $triple = if ($isArm64) { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
    $expectedSha = if ($isArm64) { $RustupInitSha256Arm64 } else { $RustupInitSha256X64 }
    $init = Join-Path ([IO.Path]::GetTempPath()) "rustup-init-$RustupVersion.exe"
    Invoke-WebRequest -UseBasicParsing -OutFile $init `
        "https://static.rust-lang.org/rustup/archive/$RustupVersion/$triple/rustup-init.exe"
    $have = (Get-FileHash -Algorithm SHA256 $init).Hash.ToLowerInvariant()
    if ($have -ne $expectedSha) { throw "rustup-init.exe has SHA-256 $have, not the pinned $expectedSha" }
    & $init -y -q --no-modify-path --profile minimal --default-toolchain none | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "rustup-init failed ($LASTEXITCODE)" }
    Remove-Item $init
}

Push-Location $root
try {
    $toml = Get-Content -Raw rust-toolchain.toml
    $value = { param($key) if ($toml -match "(?m)^$key = ([^\r\n]+)") { $Matches[1] -replace '[\[\]"\s]', '' } }
    rustup toolchain install (& $value channel) --profile (& $value profile) --component (& $value components) `
        --target (& $value targets) | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "rustup toolchain install failed ($LASTEXITCODE)" }
    rustup --version | Out-Host; rustc --version | Out-Host; cargo --version | Out-Host
} finally {
    Pop-Location
}
Split-Path (Get-Command rustup).Source
