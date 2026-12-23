param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$TargetDir = ""
)

$ErrorActionPreference = "Stop"
if (-not $TargetDir) {
    $TargetDir = Join-Path $PSScriptRoot ("..\native\win-" + $Arch)
}
$expectedMachine = if ($Arch -eq "arm64") { 0xAA64 } else { 0x8664 }

function Get-PeMachineAndImports([string]$FilePath) {
    $bytes = [System.IO.File]::ReadAllBytes($FilePath)
    if ($bytes.Length -lt 0x100 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "Invalid PE binary: $FilePath"
    }
    $peOff = [System.BitConverter]::ToInt32($bytes, 0x3C)
    $machine = [System.BitConverter]::ToUInt16($bytes, $peOff + 4)
    $numSections = [System.BitConverter]::ToUInt16($bytes, $peOff + 6)
    $optSize = [System.BitConverter]::ToUInt16($bytes, $peOff + 20)
    $optOff = $peOff + 24
    $magic = [System.BitConverter]::ToUInt16($bytes, $optOff)
    $numRvaOff = if ($magic -eq 0x20B) { $optOff + 108 } else { $optOff + 92 }
    $ddCount = [System.BitConverter]::ToUInt32($bytes, $numRvaOff)
    $ddOff = $numRvaOff + 4
    $importRva = if ($ddCount -gt 1) { [System.BitConverter]::ToUInt32($bytes, $ddOff + 8) } else { [uint32]0 }
    $delayRva = if ($ddCount -gt 13) { [System.BitConverter]::ToUInt32($bytes, $ddOff + (13 * 8)) } else { [uint32]0 }

    $secBase = $optOff + $optSize
    $sections = @()
    for ($i = 0; $i -lt $numSections; $i++) {
        $s = $secBase + ($i * 40)
        $vSize = [System.BitConverter]::ToUInt32($bytes, $s + 8)
        $vRva = [System.BitConverter]::ToUInt32($bytes, $s + 12)
        $rawSize = [System.BitConverter]::ToUInt32($bytes, $s + 16)
        $rawOff = [System.BitConverter]::ToUInt32($bytes, $s + 20)
        $sections += [PSCustomObject]@{ VRva = $vRva; Span = [Math]::Max($vSize, $rawSize); RawOff = $rawOff }
    }
    function Convert-Rva([uint32]$Rva) {
        foreach ($sec in $sections) {
            if ($Rva -ge $sec.VRva -and $Rva -lt ($sec.VRva + $sec.Span)) {
                return [int]($sec.RawOff + ($Rva - $sec.VRva))
            }
        }
        return -1
    }
    $imports = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    if ($importRva -ne 0) {
        $off = Convert-Rva $importRva
        while ($off -ge 0 -and ($off + 20) -le $bytes.Length) {
            $ilt = [System.BitConverter]::ToUInt32($bytes, $off)
            $nameRva = [System.BitConverter]::ToUInt32($bytes, $off + 12)
            $iat = [System.BitConverter]::ToUInt32($bytes, $off + 16)
            if ($ilt -eq 0 -and $nameRva -eq 0 -and $iat -eq 0) { break }
            if ($nameRva -ne 0) {
                $nOff = Convert-Rva $nameRva
                if ($nOff -ge 0) {
                    $end = $nOff
                    while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
                    [void]$imports.Add([System.Text.Encoding]::ASCII.GetString($bytes, $nOff, $end - $nOff))
                }
            }
            $off += 20
        }
    }
    if ($delayRva -ne 0) {
        $dOff = Convert-Rva $delayRva
        while ($dOff -ge 0 -and ($dOff + 32) -le $bytes.Length) {
            $attrs = [System.BitConverter]::ToUInt32($bytes, $dOff)
            $nameRva = [System.BitConverter]::ToUInt32($bytes, $dOff + 4)
            $dIat = [System.BitConverter]::ToUInt32($bytes, $dOff + 12)
            if ($attrs -eq 0 -and $nameRva -eq 0 -and $dIat -eq 0) { break }
            if ($nameRva -ne 0) {
                $nOff = Convert-Rva $nameRva
                if ($nOff -ge 0) {
                    $end = $nOff
                    while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
                    [void]$imports.Add([System.Text.Encoding]::ASCII.GetString($bytes, $nOff, $end - $nOff))
                }
            }
            $dOff += 32
        }
    }
    return [PSCustomObject]@{ Machine = $machine; Imports = $imports }
}

$pattern = if ($Arch -eq "arm64") { "mpv-dev-aarch64-2*.7z" } else { "mpv-dev-x86_64-2*.7z" }
Write-Host "Fetching latest libmpv (win-$Arch, pattern=$pattern) release..." -ForegroundColor Cyan
$headers = @{ "User-Agent" = "Saker-Setup" }
if ($env:GITHUB_TOKEN) { $headers["Authorization"] = "Bearer $env:GITHUB_TOKEN" }
$releases = Invoke-RestMethod -Uri "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest" -Headers $headers
$asset = $releases.assets | Where-Object { $_.name -like $pattern } | Select-Object -First 1
if (-not $asset -and $Arch -eq "arm64") {
    $asset = $releases.assets | Where-Object { $_.name -like "*aarch64*dev*.7z" -or $_.name -like "mpv-dev-aarch64*.7z" } | Select-Object -First 1
}
if (-not $asset) { throw "Could not find libmpv dev asset matching '$pattern'." }

New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
$tmpDir = Join-Path $env:TEMP ("mpv-dev-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $archivePath = Join-Path $tmpDir $asset.name
    curl.exe -L --fail --retry 3 -sS -o $archivePath $asset.browser_download_url
    if ($LASTEXITCODE -ne 0) { throw "Failed to download $($asset.browser_download_url)" }
    tar.exe -xf $archivePath -C $tmpDir
    if ($LASTEXITCODE -ne 0) { throw "Failed to extract $($asset.name)" }

    $dll = Get-ChildItem -Path $tmpDir -Recurse -Filter "libmpv-2.dll" | Select-Object -First 1
    if (-not $dll) { throw "libmpv-2.dll not found inside archive." }
    $mpvMeta = Get-PeMachineAndImports $dll.FullName
    if ($mpvMeta.Machine -ne $expectedMachine) {
        throw ("Downloaded libmpv-2.dll has Machine=0x{0:X4}, expected 0x{1:X4} ({2})" -f $mpvMeta.Machine, $expectedMachine, $Arch)
    }

    $destPath = Join-Path $TargetDir "libmpv-2.dll"
    Copy-Item -Path $dll.FullName -Destination $destPath -Force
    Write-Host ("Saved win-{0} libmpv-2.dll (0x{1:X4}) to {2}" -f $Arch, $mpvMeta.Machine, $destPath) -ForegroundColor Green

    # Check structured PE Import + Delay-Import tables for vulkan-1.dll!
    if ($mpvMeta.Imports.Contains("vulkan-1.dll")) {
        $msysRepo = if ($Arch -eq "arm64") { "clangarm64" } else { "clang64" }
        $vkArchPkg = if ($Arch -eq "arm64") { "mingw-w64-clang-aarch64-vulkan-loader" } else { "mingw-w64-clang-x86_64-vulkan-loader" }
        $mirrors = @(
            "https://mirror.msys2.org/mingw/$msysRepo/",
            "https://repo.msys2.org/mingw/$msysRepo/"
        )
        $vkPkgUrl = $null
        $vkPkgName = $null
        foreach ($baseUrl in $mirrors) {
            try {
                $indexHtml = (Invoke-WebRequest -Uri $baseUrl -UseBasicParsing -TimeoutSec 25).Content
                $rx = [regex]::Matches($indexHtml, ('href="(' + [regex]::Escape($vkArchPkg) + '-[^"]+\.pkg\.tar\.zst)"'))
                if ($rx.Count -gt 0) {
                    $vkPkgName = ($rx | ForEach-Object { $_.Groups[1].Value } | Sort-Object | Select-Object -Last 1)
                    $vkPkgUrl = $baseUrl + $vkPkgName
                    break
                }
            }
            catch {
                Write-Host "Mirror $baseUrl unavailable: $_" -ForegroundColor Yellow
            }
        }
        if (-not $vkPkgUrl) {
            throw "Could not resolve $vkArchPkg package from MSYS2 mirrors."
        }

        Write-Host "Fetching official Khronos vulkan-1.dll loader ($vkPkgName)..." -ForegroundColor Cyan
        $vkTmp = Join-Path $tmpDir "vk"
        New-Item -ItemType Directory -Force -Path $vkTmp | Out-Null
        $vkArchive = Join-Path $vkTmp $vkPkgName
        curl.exe -L --fail --retry 3 -sS -o $vkArchive $vkPkgUrl
        if ($LASTEXITCODE -ne 0) { throw "Failed to download $vkPkgUrl" }
        tar.exe -xf $vkArchive -C $vkTmp
        if ($LASTEXITCODE -ne 0) { throw "Failed to extract $vkPkgName" }

        $vkDll = Get-ChildItem -Path $vkTmp -Recurse -Filter "vulkan-1.dll" | Select-Object -First 1
        if (-not $vkDll) { throw "vulkan-1.dll not found inside $vkPkgName" }
        $vkMeta = Get-PeMachineAndImports $vkDll.FullName
        if ($vkMeta.Machine -ne $expectedMachine) {
            throw ("Downloaded vulkan-1.dll has Machine=0x{0:X4}, expected 0x{1:X4}" -f $vkMeta.Machine, $expectedMachine)
        }
        $vkDest = Join-Path $TargetDir "vulkan-1.dll"
        Copy-Item -Path $vkDll.FullName -Destination $vkDest -Force
        Write-Host ("Saved win-{0} vulkan-1.dll (0x{1:X4}) to {2}" -f $Arch, $vkMeta.Machine, $vkDest) -ForegroundColor Green
    }

    & (Join-Path $PSScriptRoot "verify-pe-deps.ps1") -StageDir $TargetDir -Arch $Arch
}
finally {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}
