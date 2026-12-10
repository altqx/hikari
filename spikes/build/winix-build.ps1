$ErrorActionPreference = 'Stop'
$env:RUSTC_WRAPPER = ''
$env:CARGO_BUILD_RUSTC_WRAPPER = ''
$env:CARGO_BUILD_JOBS = '3'

rustc --version
cargo --version
where.exe fxc.exe

cargo fetch --locked --manifest-path spikes/build/Cargo.toml
$t0 = Get-Date
cargo build --release --frozen --manifest-path spikes/build/Cargo.toml --target-dir out/cargo/ph-win
$elapsed = ((Get-Date) - $t0).TotalSeconds
Write-Host ("release build seconds: {0:F1}" -f $elapsed)

$exe = 'out/cargo/ph-win/release/hikari-gpui-build-spike.exe'
$item = Get-Item $exe
Write-Host ("exe bytes: {0} ({1:F2} MiB)" -f $item.Length, ($item.Length / 1MB))
$targetBytes = (Get-ChildItem -Recurse -File out/cargo/ph-win | Measure-Object -Property Length -Sum).Sum
Write-Host ("out/cargo/ph-win bytes: {0} ({1:F2} GiB)" -f $targetBytes, ($targetBytes / 1GB))

& $exe --quit-after-first-frame
& $exe --idle-ms 2000
