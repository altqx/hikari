$ErrorActionPreference = 'Continue'
$cargoBin = if ($env:CARGO_HOME) { "$env:CARGO_HOME\bin" } else { "$env:USERPROFILE\.cargo\bin" }
if (Test-Path "$cargoBin\cargo.exe") {
    $env:PATH = "$cargoBin;$env:PATH"
}
$env:RUSTC_WRAPPER = ''
$env:CARGO_BUILD_RUSTC_WRAPPER = ''
$env:CARGO_BUILD_JOBS = '3'

Write-Host "=== Toolchain ==="
rustc --version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo --version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
where.exe fxc.exe
if ($LASTEXITCODE -ne 0) { Write-Host "fxc.exe not on PATH (exit $LASTEXITCODE)" }
where.exe cl.exe
if ($LASTEXITCODE -ne 0) { Write-Host "cl.exe not on PATH (exit $LASTEXITCODE)" }

Write-Host "=== Fetch locked ==="
$tf0 = Get-Date
cargo fetch --locked --manifest-path spikes/build/Cargo.toml
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host ("fetch seconds: {0:F1}" -f ((Get-Date) - $tf0).TotalSeconds)

Write-Host "=== Offline frozen release build ==="
$t0 = Get-Date
cargo build --release --frozen --offline --manifest-path spikes/build/Cargo.toml --target-dir out/cargo/ph-win
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$elapsed = ((Get-Date) - $t0).TotalSeconds
Write-Host ("release build seconds: {0:F1}" -f $elapsed)

$exe = 'out/cargo/ph-win/release/hikari-gpui-build-spike.exe'
$item = Get-Item $exe
Write-Host ("exe bytes: {0} ({1:F2} MiB)" -f $item.Length, ($item.Length / 1MB))
$pdb = 'out/cargo/ph-win/release/hikari_gpui_build_spike.pdb'
if (Test-Path $pdb) {
    $pdbItem = Get-Item $pdb
    Write-Host ("pdb bytes: {0} ({1:F2} MiB)" -f $pdbItem.Length, ($pdbItem.Length / 1MB))
}
$targetBytes = (Get-ChildItem -Recurse -File out/cargo/ph-win | Measure-Object -Property Length -Sum).Sum
Write-Host ("out/cargo/ph-win bytes: {0} ({1:F2} GiB)" -f $targetBytes, ($targetBytes / 1GB))

Write-Host "=== DLL dependents ==="
dumpbin /nologo /dependents $exe

Write-Host "=== Startup samples (10 fresh, software/WARP) ==="
$wallMs = @()
for ($i = 1; $i -le 10; $i++) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    & $exe --quit-after-first-frame
    $code = $LASTEXITCODE
    $sw.Stop()
    $wallMs += $sw.Elapsed.TotalMilliseconds
    Write-Host ("sample {0}: exit={1} wall_ms={2:F2}" -f $i, $code, $sw.Elapsed.TotalMilliseconds)
}
$sortedWall = $wallMs | Sort-Object
Write-Host ("wall_ms p50={0:F2} p95={1:F2} max={2:F2}" -f $sortedWall[4], $sortedWall[9], $sortedWall[9])

Write-Host "=== Idle 2s memory samples (5 fresh, software/WARP) ==="
for ($i = 1; $i -le 5; $i++) {
    $proc = Start-Process -FilePath $exe -ArgumentList '--idle-ms','2000' -PassThru -NoNewWindow
    Start-Sleep -Milliseconds 1500
    $ws = 0; $peakWs = 0; $priv = 0
    if (-not $proc.HasExited) {
        $proc.Refresh()
        $ws = $proc.WorkingSet64
        $peakWs = $proc.PeakWorkingSet64
        $priv = $proc.PrivateMemorySize64
    }
    $proc.WaitForExit(15000) | Out-Null
    Write-Host ("idle sample {0}: exit={1} ws={2:F2}MiB peak_ws={3:F2}MiB private={4:F2}MiB" -f $i, $proc.ExitCode, ($ws / 1MB), ($peakWs / 1MB), ($priv / 1MB))
}
