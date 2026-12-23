param(
    [Parameter(Mandatory = $true)]
    [string]$StageDir,
    [Parameter(Mandatory = $true)]
    [ValidateSet("x64", "arm64")]
    [string]$Arch,
    [switch]$RequireExe
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $StageDir)) {
    throw "PE verification failed: StageDir does not exist: $StageDir"
}

$expectedMachine = if ($Arch -eq "arm64") { 0xAA64 } else { 0x8664 }

# Strictly inbox Windows 10/11 System32 DLLs guaranteed present on clean consumer installations
# (excluding optional runtimes like VCRUNTIME140.dll, MSVCP140.dll, or vulkan-1.dll!).
$inboxSystemDlls = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
@(
    "advapi32.dll", "avicap32.dll", "avrt.dll", "bcrypt.dll", "bcryptprimitives.dll",
    "cfgmgr32.dll", "combase.dll", "comctl32.dll", "comdlg32.dll", "crypt32.dll",
    "d2d1.dll", "d3d10warp.dll", "d3d11.dll", "d3d9.dll", "d3dcompiler_47.dll",
    "dcomp.dll", "dnsapi.dll", "dwmapi.dll", "dwrite.dll", "dxgi.dll", "dxva2.dll",
    "gdi32.dll", "hid.dll", "icu.dll", "icuuc.dll", "icuin.dll", "imm32.dll",
    "iphlpapi.dll", "kernel32.dll", "kernelbase.dll", "mf.dll", "mfplat.dll",
    "mfplay.dll", "mfreadwrite.dll", "mmdevapi.dll", "mpr.dll", "msacm32.dll",
    "msvcrt.dll", "ncrypt.dll", "netapi32.dll", "normaliz.dll", "ntdll.dll",
    "ole32.dll", "oleaut32.dll", "opengl32.dll", "powrprof.dll", "propsys.dll",
    "psapi.dll", "rpcrt4.dll", "secur32.dll", "setupapi.dll", "shcore.dll",
    "shell32.dll", "shlwapi.dll", "ucrtbase.dll", "user32.dll", "userenv.dll",
    "usp10.dll", "uxtheme.dll", "version.dll", "winhttp.dll", "winmm.dll",
    "winspool.drv", "wintrust.dll", "wldap32.dll", "ws2_32.dll", "wtsapi32.dll"
) | ForEach-Object { [void]$inboxSystemDlls.Add($_) }

$bannedRuntimeRegex = '^(vcruntime140|msvcp140|concrt140|vccorlib140|mfc140|ucrtbased|vcruntime140d|msvcp140d|libgcc_s|libstdc\+\+|libwinpthread|libc\+\+|libunwind).*\.dll$'

function Get-PeMetadata([string]$FilePath) {
    $bytes = [System.IO.File]::ReadAllBytes($FilePath)
    if ($bytes.Length -lt 0x100 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "Not a valid MZ/PE binary: $FilePath"
    }
    $peOff = [System.BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOff -le 0 -or ($peOff + 24) -gt $bytes.Length) {
        throw "Corrupt PE header offset in $FilePath"
    }
    $sig = [System.BitConverter]::ToUInt32($bytes, $peOff)
    if ($sig -ne 0x00004550) {
        throw "Invalid PE00 signature in $FilePath"
    }
    $machine = [System.BitConverter]::ToUInt16($bytes, $peOff + 4)
    $numSections = [System.BitConverter]::ToUInt16($bytes, $peOff + 6)
    $optSize = [System.BitConverter]::ToUInt16($bytes, $peOff + 20)
    $optOff = $peOff + 24
    $magic = [System.BitConverter]::ToUInt16($bytes, $optOff)
    $numRvaOff = if ($magic -eq 0x20B) { $optOff + 108 } elseif ($magic -eq 0x10B) { $optOff + 92 } else {
        throw ("Unsupported PE optional header magic 0x{0:X4} in {1}" -f $magic, $FilePath)
    }
    $ddCount = [System.BitConverter]::ToUInt32($bytes, $numRvaOff)
    $ddOff = $numRvaOff + 4
    $importRva = if ($ddCount -gt 1) { [System.BitConverter]::ToUInt32($bytes, $ddOff + 8) } else { [uint32]0 }
    # DataDirectory[13] = IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT (32-byte ImgDelayDescr entries)
    $delayImportRva = if ($ddCount -gt 13) { [System.BitConverter]::ToUInt32($bytes, $ddOff + (13 * 8)) } else { [uint32]0 }

    $secBase = $optOff + $optSize
    $sections = @()
    for ($i = 0; $i -lt $numSections; $i++) {
        $s = $secBase + ($i * 40)
        $vSize = [System.BitConverter]::ToUInt32($bytes, $s + 8)
        $vRva = [System.BitConverter]::ToUInt32($bytes, $s + 12)
        $rawSize = [System.BitConverter]::ToUInt32($bytes, $s + 16)
        $rawOff = [System.BitConverter]::ToUInt32($bytes, $s + 20)
        $span = [Math]::Max($vSize, $rawSize)
        $sections += [PSCustomObject]@{ VRva = $vRva; Span = $span; RawOff = $rawOff }
    }

    function Convert-RvaToOffset([uint32]$Rva) {
        foreach ($sec in $sections) {
            if ($Rva -ge $sec.VRva -and $Rva -lt ($sec.VRva + $sec.Span)) {
                return [int]($sec.RawOff + ($Rva - $sec.VRva))
            }
        }
        return -1
    }

    function Read-AsciiZ([int]$Off) {
        if ($Off -lt 0 -or $Off -ge $bytes.Length) { return $null }
        $end = $Off
        while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
        return [System.Text.Encoding]::ASCII.GetString($bytes, $Off, $end - $Off)
    }

    $imports = [System.Collections.Generic.List[string]]::new()
    if ($importRva -ne 0) {
        $descOff = Convert-RvaToOffset $importRva
        while ($descOff -ge 0 -and ($descOff + 20) -le $bytes.Length) {
            $ilt = [System.BitConverter]::ToUInt32($bytes, $descOff)
            $nameRva = [System.BitConverter]::ToUInt32($bytes, $descOff + 12)
            $iat = [System.BitConverter]::ToUInt32($bytes, $descOff + 16)
            if ($ilt -eq 0 -and $nameRva -eq 0 -and $iat -eq 0) { break }
            if ($nameRva -ne 0) {
                $dllName = Read-AsciiZ (Convert-RvaToOffset $nameRva)
                if ($dllName) { $imports.Add($dllName) }
            }
            $descOff += 20
        }
    }

    if ($delayImportRva -ne 0) {
        $dOff = Convert-RvaToOffset $delayImportRva
        while ($dOff -ge 0 -and ($dOff + 32) -le $bytes.Length) {
            $attrs = [System.BitConverter]::ToUInt32($bytes, $dOff)
            $dllNameRva = [System.BitConverter]::ToUInt32($bytes, $dOff + 4)
            $dIat = [System.BitConverter]::ToUInt32($bytes, $dOff + 12)
            if ($attrs -eq 0 -and $dllNameRva -eq 0 -and $dIat -eq 0) { break }
            if ($dllNameRva -ne 0) {
                $dName = Read-AsciiZ (Convert-RvaToOffset $dllNameRva)
                if ($dName) { $imports.Add($dName) }
            }
            $dOff += 32
        }
    }

    return [PSCustomObject]@{
        Machine = $machine
        Imports = $imports
        Bytes   = $bytes
    }
}

$binaries = Get-ChildItem -LiteralPath $StageDir -File | Where-Object { $_.Extension -in @(".exe", ".dll") }
if (-not $binaries -or $binaries.Count -eq 0) {
    throw "PE verification failed: No .exe or .dll binaries found in $StageDir"
}

$exePath = Join-Path $StageDir "saker.exe"
if ($RequireExe -and -not (Test-Path -LiteralPath $exePath)) {
    throw "PE verification failed: Required saker.exe missing from $StageDir"
}

$stagedFileSet = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
foreach ($b in $binaries) { [void]$stagedFileSet.Add($b.Name) }

foreach ($bin in $binaries) {
    $meta = Get-PeMetadata $bin.FullName
    if ($meta.Machine -ne $expectedMachine) {
        throw ("PE ARCH GATE FAILED: {0} has Machine=0x{1:X4}, expected 0x{2:X4} ({3})!" -f $bin.Name, $meta.Machine, $expectedMachine, $Arch)
    }

    foreach ($imp in $meta.Imports) {
        if ($imp -imatch $bannedRuntimeRegex) {
            throw ("PE CRT GATE FAILED: {0} dynamically imports non-inbox runtime '{1}'! Static CRT (+crt-static) is required." -f $bin.Name, $imp)
        }
        $isApiSet = ($imp -ilike "api-ms-win-*.dll") -or ($imp -ilike "ext-ms-win-*.dll")
        if (-not $isApiSet -and -not $inboxSystemDlls.Contains($imp) -and -not $stagedFileSet.Contains($imp)) {
            throw ("PE DEPENDENCY CLOSURE FAILED: {0} imports '{1}', which is neither an inbox Windows System32 DLL nor bundled in {2}!" -f $bin.Name, $imp, $StageDir)
        }
    }

    if ($bin.Name -ieq "saker.exe") {
        $ascii = [System.Text.Encoding]::ASCII.GetString($meta.Bytes)
        if ($ascii.Contains("color_text_raster.hlsl") -or $ascii.Contains("src/platform/windows/shaders.hlsl")) {
            throw "SHADER PORTABILITY GATE FAILED: saker.exe references external .hlsl paths instead of precompiled DXBC!"
        }
        if (-not $ascii.Contains("8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a") -or -not $ascii.Contains("PerMonitorV2")) {
            throw "MANIFEST GATE FAILED: saker.manifest (Win10/11 supportedOS + PerMonitorV2) missing from saker.exe!"
        }
    }

    Write-Host ("[PE Gate OK] {0} (0x{1:X4}, {2} static+delay imports verified)" -f $bin.Name, $meta.Machine, $meta.Imports.Count) -ForegroundColor Green
}
