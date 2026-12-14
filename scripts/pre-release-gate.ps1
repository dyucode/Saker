<#
.SYNOPSIS
    Saker Pre-Release Quality Gate (Layer 1 + Layer 2 + Layer 3)
    Independent smoke tests. Hardware and installation evidence is tracked separately.
#>
param(
    [switch]$SkipReleaseBuild,
    [string]$FixtureDir = $env:SAKER_P0_FIXTURES,
    [switch]$RequirePlayback
)

$savedEnv = @{}
foreach ($key in 'PATH','SAKER_DATA_DIR','SAKER_NO_SINGLE_INSTANCE','SAKER_P0_FIXTURES','GPUI_FXC_PATH') {
    $savedEnv[$key] = [Environment]::GetEnvironmentVariable($key)
}
$ErrorActionPreference = "Stop"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:USERPROFILE\.mingw64\mingw64\bin;$env:PATH"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot

$failures = @()
function Pass($msg) { Write-Host "[PASS] $msg" -ForegroundColor Green }
function Fail($msg) { Write-Host "[FAIL] $msg" -ForegroundColor Red; $script:failures += $msg }

$installDir = Join-Path $env:TEMP ("Saker-QA-" + [guid]::NewGuid())
$incomplete = @()
$spawned = @()
try {
    New-Item -ItemType Directory -Path $installDir | Out-Null
    $env:SAKER_DATA_DIR = Join-Path $installDir 'profile'
    $env:SAKER_NO_SINGLE_INSTANCE = '1'
    Write-Host "QA directory $installDir"
    Write-Host "==================================================================" -ForegroundColor Cyan
    Write-Host "  SAKER PRE-RELEASE QUALITY GATE (Layers 1 - 3)" -ForegroundColor Cyan
    Write-Host "==================================================================" -ForegroundColor Cyan

    # --- LAYER 1: Static & Architecture Gate ---
    Write-Host "`n[Layer 1] Static & Architecture Checks..." -ForegroundColor Yellow
    cargo fmt --check
    if ($LASTEXITCODE -eq 0) { Pass "cargo fmt --check" } else { Fail "cargo fmt --check failed" }

    cargo clippy --all-targets -- -D warnings
    if ($LASTEXITCODE -eq 0) { Pass "cargo clippy --all-targets -- -D warnings (0 warnings)" } else { Fail "cargo clippy failed" }

    $badCalls = Select-String -Path src\*.rs,src\*\*.rs -Pattern "\.unwrap\(|\.expect\(|panic!\(" | Where-Object { $_.Line -notmatch "^\s*//" }
    if (-not $badCalls) { Pass "0 unwrap/expect/panic across src/" } else { Fail ("Found forbidden unwrap/expect/panic: " + $badCalls.Count) }

    $rcText = Get-Content (Join-Path $repoRoot "saker.rc") -Raw
    if ($rcText -match '1\s+RT_MANIFEST\s+"saker\.manifest"') {
        Pass "saker.rc Common Controls v6 RT_MANIFEST intact"
    } else {
        Fail "saker.rc is missing 1 RT_MANIFEST (breaks comctl32 v6 startup!)"
    }

    # --- LAYER 2: Full Unit & Anti-Regression Suite ---
    Write-Host "`n[Layer 2] Full Unit & Anti-Regression Test Suite..." -ForegroundColor Yellow
    $results = Join-Path $installDir 'tests.txt'
    cargo test -- --test-threads=1 --nocapture | Tee-Object -FilePath $results
    if ($LASTEXITCODE -ne 0) { Fail "cargo test failed" }
    if (-not (Select-String -Path $results -SimpleMatch "P0 NAS exact")) { $incomplete += "NAS" }
    if ($FixtureDir) {
        $env:SAKER_P0_FIXTURES = (Resolve-Path -LiteralPath $FixtureDir).Path
        foreach ($sample in 'Signal.mkv','UHD60.mp4','Night.flac') {
            Get-FileHash -LiteralPath (Join-Path $FixtureDir $sample) | Format-List
        }
        $real = Join-Path $installDir 'playback.txt'
        cargo test p0_real -- --ignored --test-threads=1 --nocapture | Tee-Object -FilePath $real
        if ($LASTEXITCODE -ne 0 -or -not (Select-String -Path $real -SimpleMatch "2 passed")) { Fail "Playback regression" }
        if (Select-String -Path $real -SimpleMatch "SKIP") { $incomplete += "real audio output" }
    } else { $incomplete += "local playback fixtures" }

    # --- LAYER 3: Release Build, Portability Gate & Live 4-Workload Smoke ---
    Write-Host "`n[Layer 3] Release Build, Portability & Live Performance Redlines..." -ForegroundColor Yellow
    $releaseExe = Join-Path $repoRoot "target\release\saker.exe"
    if (-not $SkipReleaseBuild -or -not (Test-Path $releaseExe)) {
        $fxc = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
        $env:GPUI_FXC_PATH = $fxc
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    }

    $exeAscii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($releaseExe))
    if (-not $exeAscii.Contains("color_text_raster.hlsl") -and -not $exeAscii.Contains("src/platform/windows/shaders.hlsl")) {
        Pass "Portable precompiled GPUI DXBC shader gate"
    } else {
        Fail "Portability gate failed: external .hlsl paths found in saker.exe"
    }

    Get-FileHash -LiteralPath $releaseExe | Format-List
    $installExe = Join-Path $installDir "saker.exe"
    $installDll = Join-Path $installDir "libmpv-2.dll"
    $srcDll = Join-Path $repoRoot "target\release\libmpv-2.dll"
    if (-not (Test-Path $srcDll)) {
        $srcDll = Join-Path $repoRoot "native\win-x64\libmpv-2.dll"
    }
    Copy-Item -Force $releaseExe $installExe
    if (Test-Path $srcDll) {
        if (-not (Test-Path $installDll) -or ((Get-Item $installDll).Length -ne (Get-Item $srcDll).Length)) {
            Copy-Item -Force $srcDll $installDll
        }
    }
    if ((Test-Path $installDll) -and ((Get-Item $installDll).Length -gt 10MB)) {
        Pass "Bundled libmpv-2.dll present next to installed saker.exe"
    } else {
        Fail "Missing or corrupted libmpv-2.dll in $installDir"
    }
    $env:SAKER_NO_SINGLE_INSTANCE = "1"

    # 3A. Idle Welcome Smoke + RAM/CPU Redline
    $p0 = Start-Process -FilePath $installExe -PassThru -WindowStyle Hidden
    $spawned += $p0
    Start-Sleep -Milliseconds 2200
    $p0.Refresh()
    $hwndOk = (-not $p0.HasExited) -and ($p0.MainWindowHandle -ne [IntPtr]::Zero)
    $c1 = $p0.TotalProcessorTime.TotalMilliseconds
    # A 15.625 ms Windows CPU tick is ~0.087 percentage points on 12 threads
    # in 1.5 seconds. Sample longer while keeping the 0.25% threshold.
    $idleTimer = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds 15
    $p0.Refresh()
    $c2 = $p0.TotalProcessorTime.TotalMilliseconds
    $idleTimer.Stop()
    $idleRam = [Math]::Round($p0.WorkingSet64 / 1MB, 2)
    $idleCpu = [Math]::Round((($c2 - $c1) / ($idleTimer.Elapsed.TotalMilliseconds * [Environment]::ProcessorCount)) * 100.0, 3)
    if (-not $p0.HasExited) { $p0.Kill(); $p0.WaitForExit() }
    if ($hwndOk -and $idleRam -lt 25.0 -and $idleCpu -lt 0.25) {
        Pass "Idle Welcome Smoke: HWND=OK | RAM=${idleRam}MB (<25MB) | IdleCPU=${idleCpu}% (<0.25%)"
    } else {
        Fail "Idle Welcome Redline Failed: HWND=$hwndOk | RAM=${idleRam}MB | IdleCPU=${idleCpu}%"
    }

    # 3B. Live Lossless Music Smoke + RAM Redline
    $wav = Join-Path $installDir "saker_gate_music.wav"
    $sr = 48000; $ch = 2; $bps = 16; $secs = 10; $dataBytes = $sr * $ch * ($bps / 8) * $secs
    $fs = [System.IO.File]::Create($wav); $bw = New-Object System.IO.BinaryWriter($fs)
    $bw.Write([System.Text.Encoding]::ASCII.GetBytes("RIFF")); $bw.Write([uint32](36 + $dataBytes))
    $bw.Write([System.Text.Encoding]::ASCII.GetBytes("WAVEfmt ")); $bw.Write([uint32]16)
    $bw.Write([uint16]1); $bw.Write([uint16]$ch); $bw.Write([uint32]$sr)
    $bw.Write([uint32]($sr * $ch * ($bps / 8))); $bw.Write([uint16]($ch * ($bps / 8))); $bw.Write([uint16]$bps)
    $bw.Write([System.Text.Encoding]::ASCII.GetBytes("data")); $bw.Write([uint32]$dataBytes)
    $bw.Write((New-Object byte[] $dataBytes)); $bw.Close(); $fs.Close()

    Start-Sleep -Milliseconds 300
    $pm = Start-Process -FilePath $installExe -ArgumentList ('"' + $wav + '"') -PassThru -WindowStyle Hidden
    $spawned += $pm
    Start-Sleep -Milliseconds 2500
    $pm.Refresh()
    $mRam = [Math]::Round($pm.WorkingSet64 / 1MB, 2)
    $mOk = (-not $pm.HasExited) -and ($mRam -lt 40.0)
    if (-not $pm.HasExited) { $pm.Kill(); $pm.WaitForExit() }
    Remove-Item -Force $wav -ErrorAction SilentlyContinue
    if ($mOk) { Pass "Music process memory only: RAM=${mRam}MB (<40MB)" } else { Fail "Live Music Redline Failed: RAM=${mRam}MB" }

    foreach ($item in $incomplete) {
        Write-Warning "INCOMPLETE $item"
        if ($RequirePlayback) { Fail $item }
    }
    if ($failures.Count -eq 0) {
        Write-Host "  Automated checks finished. Review incomplete items and hardware QA before release." -ForegroundColor Green
        Write-Host "==================================================================" -ForegroundColor Cyan
        exit 0
    } else {
        Write-Host ("  QUALITY GATE BLOCKED (" + $failures.Count + " failures):") -ForegroundColor Red
        foreach ($f in $failures) { Write-Host "   - $f" -ForegroundColor Red }
        Write-Host "==================================================================" -ForegroundColor Cyan
        exit 1
    }
}
finally {
    foreach ($process in $spawned) {
        if (-not $process.HasExited) { $process.Kill() }
    }
    foreach ($key in $savedEnv.Keys) { [Environment]::SetEnvironmentVariable($key,$savedEnv[$key]) }
    Pop-Location
}
