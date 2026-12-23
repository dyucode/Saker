$ErrorActionPreference = "Stop"

# 1. Honour explicit GPUI_FXC_PATH if already valid
if ($env:GPUI_FXC_PATH -and (Test-Path $env:GPUI_FXC_PATH)) {
    return $env:GPUI_FXC_PATH
}

$hostArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64" -or $env:PROCESSOR_ARCHITEW6432 -eq "ARM64") {
    "arm64"
} else {
    "x64"
}

# 2. Check standard Windows 10 / 11 SDK installations FIRST for native host architecture
#    so ARM64 hosts never pick an emulated x64 fxc.exe from PATH ahead of native arm64\fxc.exe.
$kitsRoot = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$sdkCandidates = @()
if (Test-Path $kitsRoot) {
    $sdkCandidates = @(Get-ChildItem -Path $kitsRoot -Recurse -Filter "fxc.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\(arm64|x64)\\fxc\.exe$" })
    $nativeFxc = $sdkCandidates |
        Where-Object { $_.FullName -imatch "\\$hostArch\\fxc\.exe$" } |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if ($nativeFxc) {
        $env:GPUI_FXC_PATH = $nativeFxc.FullName
        return $env:GPUI_FXC_PATH
    }
}

# 3. Check PATH (or fallback non-native SDK binary)
$inPath = Get-Command fxc.exe -ErrorAction SilentlyContinue
if ($inPath -and (Test-Path $inPath.Source)) {
    $env:GPUI_FXC_PATH = $inPath.Source
    return $env:GPUI_FXC_PATH
}
if ($sdkCandidates.Count -gt 0) {
    $fallbackSdk = $sdkCandidates | Sort-Object FullName -Descending | Select-Object -First 1
    $env:GPUI_FXC_PATH = $fallbackSdk.FullName
    return $env:GPUI_FXC_PATH
}

# 4. Fallback for lightweight MinGW-only dev environments without Windows SDK:
#    Compile a tiny standalone fxc wrapper against Windows' built-in d3dcompiler_47.dll
#    producing identical /O3 DXBC C-header bytecode arrays for gpui's build.rs.
$repoRoot = Split-Path -Parent $PSScriptRoot
$toolsDir = Join-Path $repoRoot "native\tools"
New-Item -ItemType Directory -Force -Path $toolsDir | Out-Null
$shimExe = Join-Path $toolsDir "fxc-$hostArch.exe"

if (-not (Test-Path $shimExe)) {
    Write-Host "Windows SDK fxc.exe not found; building d3dcompiler_47 fxc shim ($hostArch)..." -ForegroundColor Yellow
    $shimC = Join-Path $toolsDir "fxc_shim.c"
    $cSource = @'
#include <windows.h>
#include <d3dcompiler.h>
#include <stdio.h>
#include <string.h>

#ifndef D3D_COMPILE_STANDARD_FILE_INCLUDE
#define D3D_COMPILE_STANDARD_FILE_INCLUDE ((ID3DInclude*)(UINT_PTR)1)
#endif

int wmain(int argc, wchar_t **argv) {
    const wchar_t *target = NULL, *entry = NULL, *fh = NULL, *vn = NULL, *input = NULL;
    UINT flags = D3DCOMPILE_OPTIMIZATION_LEVEL3;
    for (int i = 1; i < argc; ++i) {
        if (wcscmp(argv[i], L"/T") == 0 && i + 1 < argc) target = argv[++i];
        else if (wcscmp(argv[i], L"/E") == 0 && i + 1 < argc) entry = argv[++i];
        else if (wcscmp(argv[i], L"/Fh") == 0 && i + 1 < argc) fh = argv[++i];
        else if (wcscmp(argv[i], L"/Vn") == 0 && i + 1 < argc) vn = argv[++i];
        else if (wcscmp(argv[i], L"/O3") == 0) flags = D3DCOMPILE_OPTIMIZATION_LEVEL3;
        else if (argv[i][0] != L'/') input = argv[i];
    }
    if (!target || !entry || !fh || !vn || !input) {
        fwprintf(stderr, L"fxc_shim: missing arguments\n");
        return 1;
    }
    char target_a[64] = {0}, entry_a[128] = {0}, vn_a[128] = {0};
    WideCharToMultiByte(CP_UTF8, 0, target, -1, target_a, sizeof(target_a), NULL, NULL);
    WideCharToMultiByte(CP_UTF8, 0, entry, -1, entry_a, sizeof(entry_a), NULL, NULL);
    WideCharToMultiByte(CP_UTF8, 0, vn, -1, vn_a, sizeof(vn_a), NULL, NULL);

    ID3DBlob *code = NULL, *errs = NULL;
    HRESULT hr = D3DCompileFromFile(
        input, NULL, D3D_COMPILE_STANDARD_FILE_INCLUDE,
        entry_a, target_a, flags, 0, &code, &errs
    );
    if (FAILED(hr)) {
        if (errs) {
            fwrite(errs->lpVtbl->GetBufferPointer(errs), 1, errs->lpVtbl->GetBufferSize(errs), stderr);
            errs->lpVtbl->Release(errs);
        }
        fwprintf(stderr, L"D3DCompileFromFile failed: 0x%08X\n", (unsigned)hr);
        return 1;
    }
    FILE *out = _wfopen(fh, L"wb");
    if (!out) {
        fwprintf(stderr, L"Failed to open output header\n");
        return 1;
    }
    const unsigned char *bytes = (const unsigned char *)code->lpVtbl->GetBufferPointer(code);
    SIZE_T len = code->lpVtbl->GetBufferSize(code);
    fprintf(out, "const BYTE %s[] =\n{\n", vn_a);
    for (SIZE_T i = 0; i < len; ++i) {
        fprintf(out, "%s%3u%s", (i % 12 == 0) ? "    " : " ", bytes[i], (i + 1 < len) ? "," : "");
        if (i % 12 == 11 || i + 1 == len) fprintf(out, "\n");
    }
    fprintf(out, "};\n");
    fclose(out);
    code->lpVtbl->Release(code);
    if (errs) errs->lpVtbl->Release(errs);
    return 0;
}
'@
    [System.IO.File]::WriteAllText($shimC, $cSource, (New-Object System.Text.UTF8Encoding($false)))
    & gcc -municode -O2 $shimC -ld3dcompiler_47 -o $shimExe
    if ($LASTEXITCODE -ne 0) { throw "Failed to compile fxc_shim.c" }
    Remove-Item $shimC -Force -ErrorAction SilentlyContinue
}

$env:GPUI_FXC_PATH = $shimExe
return $env:GPUI_FXC_PATH
