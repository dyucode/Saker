param(
    [string]$Version = "1.5.1.0",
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

# 1. Ensure 4-part quad version ending in .0 for Microsoft Store Partner Center (e.g. 1.0.0 -> 1.0.0.0)
$parts = $Version.Split('.')
while ($parts.Count -lt 4) { $parts += "0" }
$VersionQuad = ($parts[0..3] -join '.')

# 2. Ensure libmpv-2.dll is present for target architecture
$libmpv = Join-Path $repoRoot ("native\win-" + $Arch + "\libmpv-2.dll")
if (-not (Test-Path $libmpv)) {
    & (Join-Path $PSScriptRoot "fetch-libmpv.ps1") -Arch $Arch
}

# 3. Ensure official Microsoft Windows SDK packaging tools (makeappx.exe, makepri.exe, signtool.exe)
function Find-WinSdkTool([string]$ToolName) {
    $cmd = Get-Command $ToolName -ErrorAction SilentlyContinue
    if ($cmd -and (Test-Path $cmd.Source)) { return $cmd.Source }

    $searchRoots = @(
        (Join-Path $repoRoot "native\tools\winsdk\bin"),
        "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    )
    foreach ($r in $searchRoots) {
        if (Test-Path $r) {
            $found = Get-ChildItem -Path $r -Recurse -Filter $ToolName -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -match "\\(arm64|x64)\\$([regex]::Escape($ToolName))$" } |
                Sort-Object FullName -Descending |
                Select-Object -First 1
            if ($found) { return $found.FullName }
        }
    }
    return $null
}

$makeappx = Find-WinSdkTool "makeappx.exe"
if (-not $makeappx) {
    Write-Host "Downloading official Microsoft.Windows.SDK.BuildTools (makeappx.exe / makepri.exe)..." -ForegroundColor Cyan
    $sdkDir = Join-Path $repoRoot "native\tools\winsdk"
    New-Item -ItemType Directory -Force -Path $sdkDir | Out-Null
    $nupkg = Join-Path $sdkDir "winsdk.zip"
    curl.exe -L -sS -o $nupkg "https://www.nuget.org/api/v2/package/Microsoft.Windows.SDK.BuildTools"
    tar.exe -xf $nupkg -C $sdkDir
    Remove-Item $nupkg -Force
    $makeappx = Find-WinSdkTool "makeappx.exe"
}
$makepri = Find-WinSdkTool "makepri.exe"
$signtool = Find-WinSdkTool "signtool.exe"
if (-not $makeappx -or -not $makepri) {
    throw "Could not locate makeappx.exe / makepri.exe."
}

# 4. Build pure-release Fat-LTO saker.exe (x64 or arm64)
$cargoTarget = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "" }
$releaseExe = if ($cargoTarget) {
    Join-Path $repoRoot "target\$cargoTarget\release\saker.exe"
} else {
    Join-Path $repoRoot "target\release\saker.exe"
}
if (-not $SkipCargoBuild -or -not (Test-Path $releaseExe)) {
    $fxcPath = & (Join-Path $PSScriptRoot "ensure-fxc.ps1")
    $env:GPUI_FXC_PATH = $fxcPath
    Write-Host "Building Saker $Arch release binary (GPUI_FXC_PATH = $fxcPath)..." -ForegroundColor Cyan
    Push-Location $repoRoot
    try {
        if ($cargoTarget) {
            cargo build --release --target $cargoTarget
        } else {
            cargo build --release
        }
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release ($Arch) failed." }
    }
    finally {
        Pop-Location
    }
}

# Portability & manifest hygiene check
$exeAscii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($releaseExe))
if ($exeAscii.Contains("color_text_raster.hlsl") -or $exeAscii.Contains("src/platform/windows/shaders.hlsl")) {
    throw "PORTABILITY GATE FAILED: saker.exe contains external .hlsl file paths!"
}

# 5. Assemble clean MSIX staging directory
$stageDir = Join-Path $outRoot ("_stage_" + $Arch)
if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "Assets") | Out-Null

Copy-Item $releaseExe (Join-Path $stageDir "saker.exe")
Copy-Item $libmpv (Join-Path $stageDir "libmpv-2.dll")
Copy-Item (Join-Path $repoRoot "LICENSE") (Join-Path $stageDir "LICENSE.txt")
Copy-Item (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md") (Join-Path $stageDir "THIRD_PARTY_NOTICES.md")
Copy-Item (Join-Path $msstoreDir "Assets\*.png") (Join-Path $stageDir "Assets")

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
$priConfig = Join-Path $outRoot "_priconfig.xml"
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
if ($SelfSignForLocalTest -and $signtool) {
    Write-Host "Creating temporary local test certificate for $Publisher..." -ForegroundColor Yellow
    $cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
        -FriendlyName "Saker MSIX Local Test" -CertStoreLocation "Cert:\CurrentUser\My" `
        -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
    $pfxPath = Join-Path $outRoot "Saker-LocalTest.pfx"
    $cerPath = Join-Path $outRoot "Saker-LocalTest.cer"
    $pwd = ConvertTo-SecureString -String "saker-test" -Force -AsPlainText
    Export-PfxCertificate -Cert $cert -FilePath $pfxPath -Password $pwd | Out-Null
    Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
    & $signtool sign /fd SHA256 /a /f $pfxPath /p "saker-test" $outMsix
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
