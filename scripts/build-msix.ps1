param(
    [string]$Version = "1.5.3.0",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$IdentityName = "dyuuuu.SakerPlayer",
    [string]$Publisher = "CN=3D65C6DD-FB8E-4CFF-9CD5-6D7B45B8165B",
    [string]$DisplayName = "Saker Player",
    [string]$PublisherDisplayName = "dyuuuu",
    [switch]$SkipCargoBuild,
    [switch]$SelfSignForLocalTest
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$msstoreDir = Join-Path $repoRoot "msstore"
$outRoot = Join-Path $repoRoot "dist\msstore"
New-Item -ItemType Directory -Force -Path $outRoot | Out-Null

# 1. Ensure 4-part quad version ending in .0 for Microsoft Store Partner Center (e.g. 1.5.3 -> 1.5.3.0)
$parts = $Version.Split('.')
while ($parts.Count -lt 4) { $parts += "0" }
$VersionQuad = ($parts[0..3] -join '.')
$VersionTriplet = ($parts[0..2] -join '.')

$cargoTomlVer = (Select-String -Path (Join-Path $repoRoot "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if ($VersionTriplet -ne $cargoTomlVer) {
    throw "Version mismatch: MSIX version '$VersionQuad' (triplet '$VersionTriplet') does not match Cargo.toml '$cargoTomlVer'."
}

# 2. Ensure libmpv-2.dll + vulkan-1.dll are present for target architecture
$nativeDir = Join-Path $repoRoot ("native\win-" + $Arch)
$libmpv = Join-Path $nativeDir "libmpv-2.dll"
$vulkanLoader = Join-Path $nativeDir "vulkan-1.dll"
if (-not (Test-Path $libmpv) -or -not (Test-Path $vulkanLoader)) {
    & (Join-Path $PSScriptRoot "fetch-libmpv.ps1") -Arch $Arch
}

$hostArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64" -or $env:PROCESSOR_ARCHITEW6432 -eq "ARM64") {
    "arm64"
} else {
    "x64"
}

# 3. Ensure official Microsoft Windows SDK packaging tools (makeappx.exe, makepri.exe, signtool.exe),
#    searching native host architecture SDK directories FIRST before falling back to PATH or x64 emulation.
function Find-WinSdkTool([string]$ToolName) {
    $searchRoots = @(
        (Join-Path $repoRoot "native\tools\winsdk\bin"),
        "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    )
    $allSdkCandidates = @()
    foreach ($r in $searchRoots) {
        if (Test-Path $r) {
            $allFound = @(Get-ChildItem -Path $r -Recurse -Filter $ToolName -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -match "\\(arm64|x64)\\$([regex]::Escape($ToolName))$" })
            $native = $allFound |
                Where-Object { $_.FullName -imatch "\\$hostArch\\$([regex]::Escape($ToolName))$" } |
                Sort-Object FullName -Descending |
                Select-Object -First 1
            if ($native) { return $native.FullName }
            $allSdkCandidates += $allFound
        }
    }

    $cmd = Get-Command $ToolName -ErrorAction SilentlyContinue
    if ($cmd -and (Test-Path $cmd.Source)) { return $cmd.Source }

    if ($allSdkCandidates.Count -gt 0) {
        return ($allSdkCandidates | Sort-Object FullName -Descending | Select-Object -First 1).FullName
    }
    return $null
}

$makeappx = Find-WinSdkTool "makeappx.exe"
if (-not $makeappx) {
    Write-Host "Downloading official Microsoft.Windows.SDK.BuildTools (makeappx.exe / makepri.exe)..." -ForegroundColor Cyan
    $sdkDir = Join-Path $repoRoot "native\tools\winsdk"
    New-Item -ItemType Directory -Force -Path $sdkDir | Out-Null
    $nupkg = Join-Path $sdkDir "winsdk.zip"
    curl.exe -L --fail -sS -o $nupkg "https://www.nuget.org/api/v2/package/Microsoft.Windows.SDK.BuildTools"
    tar.exe -xf $nupkg -C $sdkDir
    Remove-Item $nupkg -Force
    $makeappx = Find-WinSdkTool "makeappx.exe"
}
$makepri = Find-WinSdkTool "makepri.exe"
$signtool = Find-WinSdkTool "signtool.exe"
if (-not $makeappx -or -not $makepri) {
    throw "Could not locate makeappx.exe / makepri.exe."
}

# 4. Build pure-release Fat-LTO saker.exe (x64 or arm64) preserving .cargo/config.toml +crt-static
#    even if RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS was inherited from caller environment!
$rustcHost = ((& rustc -vV) | Select-String '^host:\s*(.+)$').Matches[0].Groups[1].Value.Trim()
$cargoTarget = if ($Arch -eq "arm64") {
    "aarch64-pc-windows-msvc"
} elseif ($rustcHost -like "*windows-gnu*") {
    "x86_64-pc-windows-gnu"
} else {
    "x86_64-pc-windows-msvc"
}
$releaseExe = Join-Path $repoRoot "target\$cargoTarget\release\saker.exe"

if (-not $SkipCargoBuild -or -not (Test-Path $releaseExe)) {
    $fxcPath = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
    $env:GPUI_FXC_PATH = $fxcPath
    Write-Host "Building Saker $Arch ($cargoTarget) release binary (GPUI_FXC_PATH = $fxcPath)..." -ForegroundColor Cyan
    $savedRustFlags = $env:RUSTFLAGS
    $savedEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
    Push-Location $repoRoot
    try {
        $tokens = [System.Collections.Generic.List[string]]::new()
        $hasEncoded = $null -ne $savedEncodedFlags -and $savedEncodedFlags.Length -gt 0
        if ($hasEncoded) {
            foreach ($tok in ($savedEncodedFlags -split [char]0x1F)) {
                $tokens.Add($tok)
            }
        } elseif ($savedRustFlags) {
            foreach ($tok in ($savedRustFlags -split '\s+')) {
                if ($tok) { $tokens.Add($tok) }
            }
        }
        if ($tokens.Count -eq 0) {
            Remove-Item Env:\CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
            Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
        } else {
            if ($cargoTarget -like "*-pc-windows-msvc") {
                $tokens.Add("-C")
                $tokens.Add("target-feature=+crt-static")
            }
            Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
            $env:CARGO_ENCODED_RUSTFLAGS = ($tokens -join [string][char]0x1F)
        }
        cargo build --release --target $cargoTarget
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release --target $cargoTarget failed." }
    }
    finally {
        if ($savedRustFlags) { $env:RUSTFLAGS = $savedRustFlags } else { Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue }
        if ($savedEncodedFlags) { $env:CARGO_ENCODED_RUSTFLAGS = $savedEncodedFlags } else { Remove-Item Env:\CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue }
        Pop-Location
    }
}

# 5. Assemble clean MSIX staging directory & verify full PE machine/CRT/dependency closure gate!
$stageDir = Join-Path $outRoot ("_stage_" + $Arch)
if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "Assets") | Out-Null

Copy-Item $releaseExe (Join-Path $stageDir "saker.exe") -Force
Get-ChildItem -Path $nativeDir -Filter "*.dll" | Copy-Item -Destination $stageDir -Force
Copy-Item (Join-Path $repoRoot "LICENSE") (Join-Path $stageDir "LICENSE.txt") -Force
Copy-Item (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md") (Join-Path $stageDir "THIRD_PARTY_NOTICES.md") -Force
Copy-Item (Join-Path $msstoreDir "Assets\*.png") (Join-Path $stageDir "Assets") -Force

& (Join-Path $PSScriptRoot "verify-pe-deps.ps1") -StageDir $stageDir -Arch $Arch -RequireExe

$manifestTpl = [System.IO.File]::ReadAllText((Join-Path $msstoreDir "AppxManifest.xml.template"), [System.Text.Encoding]::UTF8)
$manifestXml = $manifestTpl.
    Replace("{{IDENTITY_NAME}}", $IdentityName).
    Replace("{{PUBLISHER}}", $Publisher).
    Replace("{{DISPLAY_NAME}}", $DisplayName).
    Replace("{{PUBLISHER_DISPLAY_NAME}}", $PublisherDisplayName).
    Replace("{{VERSION_QUAD}}", $VersionQuad).
    Replace("{{PROCESSOR_ARCH}}", $Arch)

[System.IO.File]::WriteAllText(
    (Join-Path $stageDir "AppxManifest.xml"),
    $manifestXml,
    (New-Object System.Text.UTF8Encoding($false))
)

# 6. Index multi-DPI & unplated taskbar icons into resources.pri via official makepri.exe
$priConfig = Join-Path $outRoot "_priconfig_$Arch.xml"
if (Test-Path $priConfig) { Remove-Item $priConfig -Force }
& $makepri createconfig /cf $priConfig /dq en-US /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makepri createconfig failed." }

& $makepri new /pr $stageDir /cf $priConfig /mn (Join-Path $stageDir "AppxManifest.xml") /of (Join-Path $stageDir "resources.pri") /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makepri new failed." }
Remove-Item $priConfig -Force -ErrorAction SilentlyContinue

# 7. Pack official Microsoft Store MSIX archive
$outMsix = Join-Path $outRoot "Saker-$VersionQuad-$Arch.msix"
if (Test-Path $outMsix) { Remove-Item $outMsix -Force }
Write-Host "Packing Microsoft Store MSIX via $makeappx..." -ForegroundColor Cyan
& $makeappx pack /d $stageDir /p $outMsix /o
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed." }

Remove-Item $stageDir -Recurse -Force -ErrorAction SilentlyContinue

# 8. Optional local test self-signing (NOTE: Do NOT self-sign for Partner Center upload; Microsoft Store signs automatically!)
if ($SelfSignForLocalTest) {
    if (-not $signtool) {
        throw "-SelfSignForLocalTest was requested, but signtool.exe could not be located."
    }
    Write-Host "Creating temporary local test certificate for $Publisher..." -ForegroundColor Yellow
    $cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
        -FriendlyName "Saker MSIX Local Test" -CertStoreLocation "Cert:\CurrentUser\My" `
        -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
    $pfxPath = Join-Path $outRoot "Saker-LocalTest-$Arch.pfx"
    $cerPath = Join-Path $outRoot "Saker-LocalTest-$Arch.cer"
    $pwd = ConvertTo-SecureString -String "saker-test" -Force -AsPlainText
    Export-PfxCertificate -Cert $cert -FilePath $pfxPath -Password $pwd | Out-Null
    Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
    & $signtool sign /fd SHA256 /a /f $pfxPath /p "saker-test" $outMsix
    if ($LASTEXITCODE -ne 0) {
        Remove-Item $pfxPath -Force -ErrorAction SilentlyContinue
        throw "signtool sign failed for $outMsix"
    }
    Remove-Item $pfxPath -Force -ErrorAction SilentlyContinue
    Write-Host "Self-signed for local testing (trust $cerPath in LocalMachine\TrustedPeople to sideload)." -ForegroundColor Yellow
}

$sizeMB = [math]::Round((Get-Item $outMsix).Length / 1MB, 2)
$sha256 = (Get-FileHash -Path $outMsix -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Host ""
Write-Host "==================================================================" -ForegroundColor Green
Write-Host "SUCCESS! Microsoft Store MSIX Ready:" -ForegroundColor Green
Write-Host "  Package   : $outMsix ($sizeMB MB)" -ForegroundColor White
Write-Host "  Identity  : $IdentityName" -ForegroundColor White
Write-Host "  Publisher : $Publisher" -ForegroundColor White
Write-Host "  Version   : $VersionQuad ($Arch)" -ForegroundColor White
Write-Host "  SHA-256   : $sha256" -ForegroundColor White
Write-Host "==================================================================" -ForegroundColor Green
