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

Write-Host "Building optimized Saker v$Version release binary..." -ForegroundColor Cyan
Push-Location $repoRoot
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed." }
}
finally {
    Pop-Location
}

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
