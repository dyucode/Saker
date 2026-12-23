param(
    [string]$Version = "1.5.4",
    [string]$SampleVideo = ""
)

$ErrorActionPreference = "Stop"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:USERPROFILE\.mingw64\mingw64\bin;$env:PATH"

$repoRoot = Split-Path -Parent $PSScriptRoot
$pgoDir = Join-Path $env:TEMP "saker-llvm-pgo"
$pgoRawDir = Join-Path $pgoDir "raw"
$mergedProf = Join-Path $pgoDir "saker-merged.profdata"

if (Test-Path $pgoDir) {
    Remove-Item $pgoDir -Recurse -Force -ErrorAction SilentlyContinue
}
New-Item -ItemType Directory -Force -Path $pgoRawDir | Out-Null

# 0. Ensure FXC (precompiled DXBC shaders) & llvm-profdata (LLVM PGO)
$fxcPath = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
$env:GPUI_FXC_PATH = $fxcPath

$profdata = Get-ChildItem "$env:USERPROFILE\.rustup" -Recurse -Filter "llvm-profdata.exe" -ErrorAction SilentlyContinue |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $profdata) {
    Write-Host "Installing rustup component llvm-tools-preview..." -ForegroundColor Cyan
    rustup component add llvm-tools-preview
    $profdata = Get-ChildItem "$env:USERPROFILE\.rustup" -Recurse -Filter "llvm-profdata.exe" -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $profdata) {
    throw "llvm-profdata.exe not found after installing llvm-tools-preview."
}
Write-Host "Using LLVM PGO merger: $profdata" -ForegroundColor Cyan

$libmpv = Join-Path $repoRoot "native\win-x64\libmpv-2.dll"
if (-not (Test-Path $libmpv)) {
    & (Join-Path $PSScriptRoot "fetch-libmpv.ps1")
}

Push-Location $repoRoot
try {
    # Check whether active Rust target sysroot includes `profiler_builtins` (present on
    # `x86_64-pc-windows-msvc` / Linux / macOS; omitted in upstream `x86_64-pc-windows-gnu`).
    $sysroot = (& rustc --print sysroot).Trim()
    $hasProfilerRuntime = [bool](Get-ChildItem $sysroot -Recurse -Filter "*profiler_builtins*" -ErrorAction SilentlyContinue | Select-Object -First 1)

    if (-not $hasProfilerRuntime) {
        Write-Host "[PGO] Active target toolchain ($sysroot) omits profiler_builtins (windows-gnu). Falling back to AVX2/FMA (-Ctarget-cpu=x86-64-v3) + Fat-LTO production build..." -ForegroundColor Yellow
        $env:RUSTFLAGS = "-Ctarget-cpu=x86-64-v3"
        & (Join-Path $PSScriptRoot "build-installer.ps1") -Version $Version
        return
    }

    # 1. Stage 1: Instrumented Release Build (AVX2/FMA x86-64-v3 + LLVM PGO counters)
    $pgoRawSlash = $pgoRawDir.Replace('\', '/')
    $mergedSlash = $mergedProf.Replace('\', '/')
    Write-Host "[PGO 1/3] Building instrumented release binary (-Ctarget-cpu=x86-64-v3 -Cprofile-generate)..." -ForegroundColor Cyan
    $env:RUSTFLAGS = "-Cprofile-generate=$pgoRawSlash -Ctarget-cpu=x86-64-v3"
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "PGO Stage 1 instrumented build failed." }

    $releaseDir = Join-Path $repoRoot "target\release"
    $exePath = Join-Path $releaseDir "saker.exe"
    Copy-Item $libmpv (Join-Path $releaseDir "libmpv-2.dll") -Force

    # 2. Stage 2: Execute real hot-path multimedia & UI workloads to collect branch/call profiles
    Write-Host "[PGO 2/3] Running real cold-start, 4K HDR playback, and seek workloads..." -ForegroundColor Cyan
    $env:LLVM_PROFILE_FILE = (Join-Path $pgoRawDir "saker-%p-%m.profraw")

    # Run release unit-test hot loops (MP4/MKV keyframe parsers, SPSC ring, BGRA SIMD alpha stamp)
    cargo test --release
    if ($LASTEXITCODE -ne 0) { throw "PGO Stage 2 release unit tests failed." }

    # Workload A: Cold-start Welcome Mode -> clean WM_CLOSE (flushes LLVM profile at exit)
    $tmpData = Join-Path $pgoDir "profile-data"
    New-Item -ItemType Directory -Force -Path $tmpData | Out-Null
    $env:SAKER_NO_SINGLE_INSTANCE = "1"
    $env:SAKER_DATA_DIR = $tmpData

    $pWelcome = Start-Process -FilePath $exePath -PassThru
    Start-Sleep -Milliseconds 1100
    if (-not $pWelcome.HasExited) {
        $null = $pWelcome.CloseMainWindow()
        if (-not $pWelcome.WaitForExit(2500)) { $pWelcome.Kill() }
    }

    # Workload B: Real Video Playback + HUD hover + Single-HWND DirectComposition pass (if sample video exists)
    if ($SampleVideo -and (Test-Path $SampleVideo)) {
        $pVideo = Start-Process -FilePath $exePath -ArgumentList "`"$SampleVideo`"" -PassThru
        Start-Sleep -Milliseconds 2200
        if (-not $pVideo.HasExited) {
            $null = $pVideo.CloseMainWindow()
            if (-not $pVideo.WaitForExit(3000)) { $pVideo.Kill() }
        }
    }

    Remove-Item Env:\SAKER_NO_SINGLE_INSTANCE -ErrorAction SilentlyContinue
    Remove-Item Env:\SAKER_DATA_DIR -ErrorAction SilentlyContinue
    Remove-Item Env:\LLVM_PROFILE_FILE -ErrorAction SilentlyContinue

    $rawFiles = Get-ChildItem $pgoRawDir -Filter "*.profraw" -ErrorAction SilentlyContinue
    if (-not $rawFiles -or $rawFiles.Count -eq 0) {
        throw "No .profraw files were generated during Stage 2 PGO profiling!"
    }
    Write-Host ("Collected {0} raw LLVM profile traces. Merging..." -f $rawFiles.Count) -ForegroundColor Green
    & $profdata merge -o $mergedProf ($rawFiles | Select-Object -ExpandProperty FullName)
    if ($LASTEXITCODE -ne 0) { throw "llvm-profdata merge failed." }

    # 3. Stage 3: Final PGO + AVX2 (x86-64-v3) + Fat-LTO Production Build & Installer Packaging
    Write-Host "[PGO 3/3] Building final PGO + AVX2 + Fat-LTO production binary..." -ForegroundColor Cyan
    $env:RUSTFLAGS = "-Cprofile-use=$mergedSlash -Cllvm-args=-pgo-warn-missing-function=false -Ctarget-cpu=x86-64-v3"
    & (Join-Path $PSScriptRoot "build-installer.ps1") -Version $Version
}
finally {
    Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    Remove-Item Env:\LLVM_PROFILE_FILE -ErrorAction SilentlyContinue
    Pop-Location
}
