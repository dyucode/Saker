param(
    [string]$Version = "1.5.3",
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

if ($Pgo -and $Arch -eq "arm64") {
    throw "-Pgo is currently supported for x64 native training builds only; omit -Pgo when building -Arch arm64."
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoTomlVer = (Select-String -Path (Join-Path $repoRoot "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if ($Version -ne $cargoTomlVer) {
    throw "Version mismatch: -Version '$Version' does not match Cargo.toml version '$cargoTomlVer'."
}

$distDir = Join-Path $repoRoot "dist"
$iss = Join-Path $repoRoot "installer\Saker.iss"
$nativeDir = Join-Path $repoRoot ("native\win-" + $Arch)
$libmpv = Join-Path $nativeDir "libmpv-2.dll"
$vulkanLoader = Join-Path $nativeDir "vulkan-1.dll"

if (-not (Test-Path $libmpv) -or -not (Test-Path $vulkanLoader)) {
    Write-Host "Fetching native runtime DLLs (win-${Arch}: libmpv-2.dll + vulkan-1.dll)..." -ForegroundColor Cyan
    & (Join-Path $PSScriptRoot "fetch-libmpv.ps1") -Arch $Arch
}

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$fxcPath = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
$env:GPUI_FXC_PATH = $fxcPath
Write-Host "Using HLSL compiler GPUI_FXC_PATH = $fxcPath" -ForegroundColor Cyan

$savedRustFlags = $env:RUSTFLAGS
$savedEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS

function Set-CleanCargoRustFlags([string]$TargetTriple, [string]$BaseFlags, [string]$BaseEncoded, [string]$ExtraFlag) {
    $needsStaticCrt = $TargetTriple -like "*-pc-windows-msvc"
    $tokens = [System.Collections.Generic.List[string]]::new()
    $hasEncoded = $null -ne $BaseEncoded -and $BaseEncoded.Length -gt 0
    if ($hasEncoded) {
        foreach ($tok in ($BaseEncoded -split [char]0x1F)) {
            $tokens.Add($tok)
        }
    } elseif ($BaseFlags) {
        foreach ($tok in ($BaseFlags -split '\s+')) {
            if ($tok) { $tokens.Add($tok) }
        }
    }
    if ($ExtraFlag) {
        $tokens.Add($ExtraFlag)
    }
    if ($tokens.Count -eq 0) {
        # Leave both unset so .cargo/config.toml [target.*.rustflags] applies cleanly!
        Remove-Item Env:\CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
        Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    } else {
        # Always append an authoritative trailing +crt-static token on MSVC targets and emit
        # unit-separated CARGO_ENCODED_RUSTFLAGS so paths containing spaces are never split!
        if ($needsStaticCrt) {
            $tokens.Add("-C")
            $tokens.Add("target-feature=+crt-static")
        }
        Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
        $env:CARGO_ENCODED_RUSTFLAGS = ($tokens -join [string][char]0x1F)
    }
}

Push-Location $repoRoot
try {
    $rustcHost = ((& rustc -vV) | Select-String '^host:\s*(.+)$').Matches[0].Groups[1].Value.Trim()
    $cargoTarget = if ($Arch -eq "arm64") {
        "aarch64-pc-windows-msvc"
    } elseif ($rustcHost -like "*windows-gnu*") {
        "x86_64-pc-windows-gnu"
    } else {
        "x86_64-pc-windows-msvc"
    }

    if ($Arch -eq "arm64") {
        Write-Host "=== Building Native Windows ARM64 ($cargoTarget · Static CRT · NEON Fat-LTO) ===" -ForegroundColor Magenta
        Set-CleanCargoRustFlags $cargoTarget $savedRustFlags $savedEncodedFlags ""
        cargo build --release --target $cargoTarget
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release --target $cargoTarget failed." }
    } elseif ($Pgo) {
        Write-Host "=== 2-Stage LLVM PGO Build Enabled ($cargoTarget) ===" -ForegroundColor Magenta
        $sysroot = (& rustc --print sysroot).Trim()
        $hasProfilerRuntime = [bool](Get-ChildItem -Path $sysroot -Recurse -Filter "*profiler_builtins*" -ErrorAction SilentlyContinue | Select-Object -First 1)
        $llvmProfdata = Get-ChildItem -Path $sysroot -Recurse -Filter "llvm-profdata.exe" -ErrorAction SilentlyContinue |
            Select-Object -First 1 -ExpandProperty FullName
        if (-not $hasProfilerRuntime -or -not $llvmProfdata) {
            Write-Host "[PGO] Active Rust toolchain ($sysroot) lacks profiler_builtins or llvm-profdata; building standard Fat-LTO release..." -ForegroundColor Yellow
            Set-CleanCargoRustFlags $cargoTarget $savedRustFlags $savedEncodedFlags ""
            cargo build --release --target $cargoTarget
            if ($LASTEXITCODE -ne 0) { throw "cargo build --release --target $cargoTarget failed." }
        }
        else {
            Write-Host "Found llvm-profdata: $llvmProfdata" -ForegroundColor Cyan

            $pgoDir = Join-Path $repoRoot "target\pgo-data"
            if (Test-Path $pgoDir) { Remove-Item $pgoDir -Recurse -Force }
            New-Item -ItemType Directory -Force -Path $pgoDir | Out-Null
            $profData = Join-Path $pgoDir "merged.profdata"
            $pgoDirSlash = $pgoDir.Replace('\', '/')
            $profDataSlash = $profData.Replace('\', '/')

            Write-Host "[PGO Stage 1/2] Building instrumented training binary..." -ForegroundColor Cyan
            Set-CleanCargoRustFlags $cargoTarget $savedRustFlags $savedEncodedFlags "-Cprofile-generate=$pgoDirSlash"
            $env:LLVM_PROFILE_FILE = (Join-Path $pgoDir "saker-%p-%m.profraw")
            cargo build --release --target $cargoTarget
            if ($LASTEXITCODE -ne 0) { throw "PGO Stage 1 cargo build failed." }

            $targetRelDir = Join-Path $repoRoot "target\$cargoTarget\release"
            $instExe = Join-Path $targetRelDir "saker.exe"
            Get-ChildItem -Path $nativeDir -Filter "*.dll" | Copy-Item -Destination $targetRelDir -Force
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

            Write-Host "[PGO Stage 1/2] Training Rust kernel hot-path benchmarks..." -ForegroundColor Cyan
            cargo test --release --target $cargoTarget -- --test-threads=1 `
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
                Write-Host "[PGO] Warning: No .profraw files generated in this environment; falling back to clean Fat-LTO build." -ForegroundColor Yellow
                Remove-Item Env:\LLVM_PROFILE_FILE -ErrorAction SilentlyContinue
                Set-CleanCargoRustFlags $cargoTarget $savedRustFlags $savedEncodedFlags ""
                cargo build --release --target $cargoTarget
                if ($LASTEXITCODE -ne 0) { throw "Fallback cargo build --release failed." }
            }
            else {
                Write-Host "[PGO Merge] Merging $($rawProfiles.Count) .profraw profile(s) -> $profData" -ForegroundColor Cyan
                & $llvmProfdata merge -o $profData ($rawProfiles | ForEach-Object { $_.FullName })
                if ($LASTEXITCODE -ne 0) { throw "llvm-profdata merge failed." }

                Write-Host "[PGO Stage 2/2] Building PGO-optimized Saker v$Version release binary..." -ForegroundColor Magenta
                Remove-Item Env:\LLVM_PROFILE_FILE -ErrorAction SilentlyContinue
                Set-CleanCargoRustFlags $cargoTarget $savedRustFlags $savedEncodedFlags "-Cprofile-use=$profDataSlash"
                Write-Host "Active RUSTFLAGS = $($env:RUSTFLAGS)" -ForegroundColor Cyan
                cargo build --release --target $cargoTarget
                if ($LASTEXITCODE -ne 0) { throw "PGO Stage 2 cargo build --release failed." }
            }
        }
    }
    else {
        Write-Host "Building optimized Saker v$Version ($cargoTarget) release binary..." -ForegroundColor Cyan
        Set-CleanCargoRustFlags $cargoTarget $savedRustFlags $savedEncodedFlags ""
        cargo build --release --target $cargoTarget
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release --target $cargoTarget failed." }
    }
}
finally {
    if ($savedRustFlags) {
        $env:RUSTFLAGS = $savedRustFlags
    } else {
        Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    }
    if ($savedEncodedFlags) {
        $env:CARGO_ENCODED_RUSTFLAGS = $savedEncodedFlags
    } else {
        Remove-Item Env:\CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
    }
    Pop-Location
}

$relDir = Join-Path $repoRoot "target\$cargoTarget\release"
$builtExe = Join-Path $relDir "saker.exe"

# Build Portable ZIP staging directory & verify full PE machine/CRT/dependency closure gate FIRST!
$portableStage = Join-Path $distDir "Saker-Portable-$Version-$Arch"
if (Test-Path $portableStage) { Remove-Item $portableStage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $portableStage | Out-Null

Copy-Item $builtExe $portableStage -Force
Get-ChildItem -Path $nativeDir -Filter "*.dll" | Copy-Item -Destination $portableStage -Force
Copy-Item (Join-Path $repoRoot "LICENSE") $portableStage -Force
Copy-Item (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md") $portableStage -Force
Copy-Item (Join-Path $repoRoot "README.md") $portableStage -Force

& (Join-Path $PSScriptRoot "verify-pe-deps.ps1") -StageDir $portableStage -Arch $Arch -RequireExe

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
    curl.exe -L --fail -sS -o $setup "https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe"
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

$outZip = Join-Path $distDir "Saker-Portable-$Version-$Arch.zip"
if (Test-Path $outZip) { Remove-Item $outZip -Force }
Compress-Archive -Path "$portableStage\*" -DestinationPath $outZip -CompressionLevel Optimal
Remove-Item $portableStage -Recurse -Force

$zipMB = [math]::Round((Get-Item $outZip).Length / 1MB, 2)
Write-Host "SUCCESS! Portable archive created: $outZip ($zipMB MB)" -ForegroundColor Green

$sumsPath = Join-Path $distDir "SHA256SUMS.txt"
$allMatchingArtifacts = Get-ChildItem -Path $distDir -File |
    Where-Object { $_.Name -match "^Saker-(Setup|Portable)-$([regex]::Escape($Version))-(x64|arm64)\.(exe|zip)$" } |
    Sort-Object Name
$lines = foreach ($f in $allMatchingArtifacts) {
    $h = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $($f.Name)"
}
[System.IO.File]::WriteAllLines($sumsPath, $lines, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "SUCCESS! SHA256SUMS written: $sumsPath" -ForegroundColor Green
