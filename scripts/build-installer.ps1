param(
    [string]$Version = "1.5.1",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [switch]$Pgo,
    [string]$PgoSample = ""
)

$ErrorActionPreference = "Stop"
if (Test-Path "$env:USERPROFILE\.mingw64\mingw64\bin") {
    $env:PATH = "$env:USERPROFILE\.mingw64\mingw64\bin;$env:PATH"
}
if (Test-Path "$env:USERPROFILE\.cargo\bin") {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$distDir = Join-Path $repoRoot "dist"
$iss = Join-Path $repoRoot "installer\Saker.iss"

$libmpv = Join-Path $repoRoot ("native\win-" + $Arch + "\libmpv-2.dll")
if (-not (Test-Path $libmpv)) {
    Write-Host "Fetching libmpv-2.dll (win-$Arch)..." -ForegroundColor Cyan
    & (Join-Path $PSScriptRoot "fetch-libmpv.ps1") -Arch $Arch
}

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$fxcPath = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
$env:GPUI_FXC_PATH = $fxcPath
Write-Host "Using HLSL compiler GPUI_FXC_PATH = $fxcPath" -ForegroundColor Cyan

Push-Location $repoRoot
try {
    $cargoTarget = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "" }
    $baseFlags = if ($env:RUSTFLAGS) {
        $env:RUSTFLAGS
    } else {
        # Universal x86-64 / ARM64 baseline (prevents 0xC000001D Illegal Instruction on non-AVX2 CPUs;
        # hot DSP loops use runtime AVX2/FMA & NEON SIMD feature dispatch).
        ""
    }

    if ($Arch -eq "arm64") {
        Write-Host "=== Building Native Windows ARM64 ($cargoTarget · NEON Fat-LTO) ===" -ForegroundColor Magenta
        $env:RUSTFLAGS = $baseFlags
        cargo build --release --target $cargoTarget
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release --target $cargoTarget failed." }
    } elseif ($Pgo) {
        Write-Host "=== 2-Stage LLVM PGO Build Enabled ===" -ForegroundColor Magenta
        $sysroot = (& rustc --print sysroot).Trim()
        $hasProfilerRuntime = [bool](Get-ChildItem -Path $sysroot -Recurse -Filter "*profiler_builtins*" -ErrorAction SilentlyContinue | Select-Object -First 1)
        $llvmProfdata = Get-ChildItem -Path $sysroot -Recurse -Filter "llvm-profdata.exe" -ErrorAction SilentlyContinue |
            Select-Object -First 1 -ExpandProperty FullName
        if (-not $hasProfilerRuntime -or -not $llvmProfdata) {
            Write-Host "[PGO] Active Rust toolchain ($sysroot) lacks profiler_builtins or llvm-profdata (upstream windows-gnu omits profiler_builtins; windows-msvc / CI supports full PGO). Falling back to AVX2/FMA (-Ctarget-cpu=x86-64-v3) + Fat-LTO..." -ForegroundColor Yellow
            $env:RUSTFLAGS = $baseFlags
            Write-Host "Active RUSTFLAGS = $($env:RUSTFLAGS)" -ForegroundColor Cyan
            cargo build --release
            if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed." }
        }
        else {
            Write-Host "Found llvm-profdata: $llvmProfdata" -ForegroundColor Cyan

            $pgoDir = Join-Path $repoRoot "target\pgo-data"
            if (Test-Path $pgoDir) { Remove-Item $pgoDir -Recurse -Force }
            New-Item -ItemType Directory -Force -Path $pgoDir | Out-Null
            $profData = Join-Path $pgoDir "merged.profdata"
            $pgoDirSlash = $pgoDir.Replace('\', '/')
            $profDataSlash = $profData.Replace('\', '/')

            # Stage 1: Instrumented build + representative training workload
            Write-Host "[PGO Stage 1/2] Building instrumented training binary..." -ForegroundColor Cyan
            $env:RUSTFLAGS = "$baseFlags -Cprofile-generate=$pgoDirSlash"
            $env:LLVM_PROFILE_FILE = (Join-Path $pgoDir "saker-%p-%m.profraw")
            cargo build --release
            if ($LASTEXITCODE -ne 0) { throw "PGO Stage 1 cargo build failed." }

            $instExe = Join-Path $repoRoot "target\release\saker.exe"
            Copy-Item $libmpv (Join-Path $repoRoot "target\release\libmpv-2.dll") -Force
            $trainSample = $PgoSample
            if (-not $trainSample) {
                $autoCandidates = @(
                    "\\192.168.0.99\Movie\E04.mkv",
                    "\\192.168.0.99\Movie\E04 (high).mp4"
                )
                foreach ($cand in $autoCandidates) {
                    if (Test-Path -LiteralPath $cand -ErrorAction SilentlyContinue) {
                        $trainSample = $cand
                        break
                    }
                }
            }

            Write-Host "[PGO Stage 1/2] Running live UI/media profile training..." -ForegroundColor Cyan
            $tmpData = Join-Path $pgoDir "profile-data"
            New-Item -ItemType Directory -Force -Path $tmpData | Out-Null
            $env:SAKER_NO_SINGLE_INSTANCE = "1"
            $env:SAKER_DATA_DIR = $tmpData
            $runArgs = if ($trainSample) { @($trainSample) } else { @() }
            $proc = if ($runArgs.Count -gt 0) {
                Start-Process -FilePath $instExe -ArgumentList $runArgs -PassThru
            } else {
                Start-Process -FilePath $instExe -PassThru
            }
            Start-Sleep -Seconds $(if ($trainSample) { 6 } else { 3 })
            if (-not $proc.HasExited) {
                $null = $proc.CloseMainWindow()
                if (-not $proc.WaitForExit(5000)) {
                    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                }
            }
            Remove-Item Env:\SAKER_NO_SINGLE_INSTANCE -ErrorAction SilentlyContinue
            Remove-Item Env:\SAKER_DATA_DIR -ErrorAction SilentlyContinue

            # Also train hot Rust kernel benchmarks (WSOLA AVX2, Optical Shader, Ring Buffer, CNG SHA-256)
            Write-Host "[PGO Stage 1/2] Training Rust kernel hot-path benchmarks..." -ForegroundColor Cyan
            cargo test --release -- --test-threads=1 `
                test_precompiled_dxbc_optical_shaders_load_and_dispatch_4k_p010 `
                test_wsola `
                test_telemetry_ring_and_stack_timestamp_formatting `
                test_spsc_ring_bulk_push_slice_wraparound `
                test_windows_cng_bcrypt_streaming_sha256_nist_vectors
            if ($LASTEXITCODE -ne 0) {
                Write-Host "Warning: Some PGO training tests returned non-zero; continuing with collected profiles." -ForegroundColor Yellow
            }

            $rawProfiles = Get-ChildItem -Path $pgoDir -Filter "*.profraw" -ErrorAction SilentlyContinue
            if (-not $rawProfiles -or $rawProfiles.Count -eq 0) {
                Write-Host "[PGO] Warning: No .profraw files generated in this environment; falling back to clean AVX2/FMA (-Ctarget-cpu=x86-64-v3) + Fat-LTO build." -ForegroundColor Yellow
                Remove-Item Env:\LLVM_PROFILE_FILE -ErrorAction SilentlyContinue
                $env:RUSTFLAGS = $baseFlags
                cargo build --release
                if ($LASTEXITCODE -ne 0) { throw "Fallback cargo build --release failed." }
            }
            else {
                Write-Host "[PGO Merge] Merging $($rawProfiles.Count) .profraw profile(s) -> $profData" -ForegroundColor Cyan
                & $llvmProfdata merge -o $profData ($rawProfiles | ForEach-Object { $_.FullName })
                if ($LASTEXITCODE -ne 0) { throw "llvm-profdata merge failed." }

                # Stage 2: Final PGO-optimized release binary
                Write-Host "[PGO Stage 2/2] Building PGO-optimized Saker v$Version release binary..." -ForegroundColor Magenta
                Remove-Item Env:\LLVM_PROFILE_FILE -ErrorAction SilentlyContinue
                $env:RUSTFLAGS = "$baseFlags -Cprofile-use=$profDataSlash"
                Write-Host "Active RUSTFLAGS = $($env:RUSTFLAGS)" -ForegroundColor Cyan
                cargo build --release
                if ($LASTEXITCODE -ne 0) { throw "PGO Stage 2 cargo build --release failed." }
            }
        }
    }
    else {
        Write-Host "Building optimized Saker v$Version release binary..." -ForegroundColor Cyan
        $env:RUSTFLAGS = $baseFlags
        Write-Host "Active RUSTFLAGS = $($env:RUSTFLAGS)" -ForegroundColor Cyan
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed." }
    }
}
finally {
    Pop-Location
}

# Strict binary portability & manifest gate:
# Verify GPUI shaders are 100% precompiled into DXBC bytecode (zero build-machine .hlsl paths)
# and that saker.manifest (Win10/11 supportedOS + PerMonitorV2) is embedded.
$relDir = if ($Arch -eq "arm64") {
    Join-Path $repoRoot "target\aarch64-pc-windows-msvc\release"
} else {
    Join-Path $repoRoot "target\release"
}
$builtExe = Join-Path $relDir "saker.exe"
$exeAscii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($builtExe))
if ($exeAscii.Contains("color_text_raster.hlsl") -or $exeAscii.Contains("src/platform/windows/shaders.hlsl")) {
    throw "PORTABILITY GATE FAILED: saker.exe still references external .hlsl paths instead of precompiled DXBC!"
}
if (-not $exeAscii.Contains("8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a") -or -not $exeAscii.Contains("PerMonitorV2")) {
    throw "MANIFEST GATE FAILED: saker.manifest (Win10/11 supportedOS + PerMonitorV2) is missing from saker.exe!"
}
Write-Host "Verified binary portability gate: precompiled DXBC shaders + Win10/11 manifest OK." -ForegroundColor Green

$isccCandidates = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files (x86)\Inno Setup 7\ISCC.exe",
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 7\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
)
$iscc = $isccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    Write-Host "Installing Inno Setup 7 (user-level)..." -ForegroundColor Yellow
    $setup = Join-Path $env:TEMP "innosetup-7.1.1-x64.exe"
    $dir = "$env:LOCALAPPDATA\Programs\Inno Setup 7"
    curl.exe -L -sS -o $setup "https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe"
    Start-Process -FilePath $setup -ArgumentList "/CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$dir`"" -Wait
    Remove-Item $setup -Force -ErrorAction SilentlyContinue
    $iscc = Join-Path $dir "ISCC.exe"
}

Write-Host "Compiling Saker v$Version ($Arch) Windows Installer via $iscc..." -ForegroundColor Cyan
& $iscc "/DMyAppVersion=$Version" "/DMyAppArch=$Arch" "/DReleaseDir=$relDir" $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC compilation failed." }

$outExe = Join-Path $distDir "Saker-Setup-$Version-$Arch.exe"
$sizeMB = [math]::Round((Get-Item $outExe).Length / 1MB, 2)
Write-Host "SUCCESS! Installer created: $outExe ($sizeMB MB)" -ForegroundColor Green

# Build Portable ZIP archive (zero-registry standalone bundle)
$portableStage = Join-Path $distDir "Saker-Portable-$Version-$Arch"
if (Test-Path $portableStage) { Remove-Item $portableStage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $portableStage | Out-Null

Copy-Item $builtExe $portableStage
Copy-Item $libmpv $portableStage
Copy-Item (Join-Path $repoRoot "LICENSE") $portableStage
Copy-Item (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md") $portableStage
Copy-Item (Join-Path $repoRoot "README.md") $portableStage

$outZip = Join-Path $distDir "Saker-Portable-$Version-$Arch.zip"
if (Test-Path $outZip) { Remove-Item $outZip -Force }
Compress-Archive -Path "$portableStage\*" -DestinationPath $outZip -CompressionLevel Optimal
Remove-Item $portableStage -Recurse -Force

$zipMB = [math]::Round((Get-Item $outZip).Length / 1MB, 2)
Write-Host "SUCCESS! Portable archive created: $outZip ($zipMB MB)" -ForegroundColor Green

# Generate SHA256SUMS.txt
$sumsPath = Join-Path $distDir "SHA256SUMS.txt"
$lines = foreach ($f in @($outExe, $outZip)) {
    $h = (Get-FileHash -Path $f -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $(Split-Path -Leaf $f)"
}
[System.IO.File]::WriteAllLines($sumsPath, $lines, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "SUCCESS! SHA256SUMS written: $sumsPath" -ForegroundColor Green
