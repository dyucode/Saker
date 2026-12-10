param(
    [string]$Version = "1.0.0"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$distDir = Join-Path $repoRoot "dist"
$iss = Join-Path $repoRoot "installer\Saker.iss"

$libmpv = Join-Path $repoRoot "native\win-x64\libmpv-2.dll"
if (-not (Test-Path $libmpv)) {
    Write-Host "Fetching libmpv-2.dll..." -ForegroundColor Cyan
    & (Join-Path $PSScriptRoot "fetch-libmpv.ps1")
}

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$fxcPath = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
$env:GPUI_FXC_PATH = $fxcPath
Write-Host "Using HLSL compiler GPUI_FXC_PATH = $fxcPath" -ForegroundColor Cyan

Write-Host "Building optimized Saker v$Version release binary..." -ForegroundColor Cyan
Push-Location $repoRoot
try {
    if (-not $env:RUSTFLAGS) {
        $env:RUSTFLAGS = "-Ctarget-cpu=x86-64-v3"
    }
    Write-Host "Active RUSTFLAGS = $($env:RUSTFLAGS)" -ForegroundColor Cyan
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed." }
}
finally {
    Pop-Location
}

# Strict binary portability & manifest gate:
# Verify GPUI shaders are 100% precompiled into DXBC bytecode (zero build-machine .hlsl paths)
# and that saker.manifest (Win10/11 supportedOS + PerMonitorV2) is embedded.
$builtExe = Join-Path $repoRoot "target\release\saker.exe"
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

Write-Host "Compiling Saker v$Version Windows Installer via $iscc..." -ForegroundColor Cyan
& $iscc "/DMyAppVersion=$Version" $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC compilation failed." }

$outExe = Join-Path $distDir "Saker-Setup-$Version-x64.exe"
$sizeMB = [math]::Round((Get-Item $outExe).Length / 1MB, 2)
Write-Host "SUCCESS! Installer created: $outExe ($sizeMB MB)" -ForegroundColor Green

# Build Portable ZIP archive (zero-registry standalone bundle)
$portableStage = Join-Path $distDir "Saker-Portable-$Version-x64"
if (Test-Path $portableStage) { Remove-Item $portableStage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $portableStage | Out-Null

Copy-Item (Join-Path $repoRoot "target\release\saker.exe") $portableStage
Copy-Item $libmpv $portableStage
Copy-Item (Join-Path $repoRoot "LICENSE") $portableStage
Copy-Item (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md") $portableStage
Copy-Item (Join-Path $repoRoot "README.md") $portableStage

$outZip = Join-Path $distDir "Saker-Portable-$Version-x64.zip"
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
