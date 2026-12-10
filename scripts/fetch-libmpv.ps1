param(
    [string]$TargetDir = (Join-Path $PSScriptRoot "..\native\win-x64")
)

$ErrorActionPreference = "Stop"
Write-Host "Fetching latest libmpv (win-x64) release..." -ForegroundColor Cyan
$headers = @{ "User-Agent" = "Saker-Setup" }
if ($env:GITHUB_TOKEN) { $headers["Authorization"] = "Bearer $env:GITHUB_TOKEN" }
$releases = Invoke-RestMethod -Uri "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest" -Headers $headers
$asset = $releases.assets | Where-Object { $_.name -like "mpv-dev-x86_64-2*.7z" } | Select-Object -First 1
if (-not $asset) { throw "Could not find mpv-dev-x86_64 asset." }

New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
$tmpDir = Join-Path $env:TEMP ("mpv-dev-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $archivePath = Join-Path $tmpDir $asset.name
    curl.exe -L -sS -o $archivePath $asset.browser_download_url
    tar.exe -xf $archivePath -C $tmpDir
    $dll = Get-ChildItem -Path $tmpDir -Recurse -Filter "libmpv-2.dll" | Select-Object -First 1
    if (-not $dll) { throw "libmpv-2.dll not found inside archive." }
    $destPath = Join-Path $TargetDir "libmpv-2.dll"
    Copy-Item -Path $dll.FullName -Destination $destPath -Force
    Write-Host "Saved to $destPath" -ForegroundColor Green
}
finally {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}
