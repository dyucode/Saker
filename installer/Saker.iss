#define MyAppName "Saker"
#ifndef MyAppVersion
#define MyAppVersion "1.5.3"
#endif
#ifndef MyAppArch
#define MyAppArch "x64"
#endif
#define MyAppPublisher "dyucode"
#define MyAppURL "https://github.com/dyucode/Saker"
#define MyAppExeName "saker.exe"
#define MyAppProgId "Saker.Media"
#ifndef ReleaseDir
#define ReleaseDir "..\target\release"
#endif

[Setup]
AppId={{8E7A2C14-5D9B-4A63-9F1E-2C4B7A8D3E91}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=Saker-Setup-{#MyAppVersion}-{#MyAppArch}
SetupIconFile=..\assets\brand\saker-icon.ico
WizardImageFile=..\assets\brand\saker-installer-sidebar.bmp
WizardSmallImageFile=..\assets\brand\saker-installer-small.bmp
UninstallDisplayIcon={app}\{#MyAppExeName},0
UninstallDisplayName={#MyAppName} — Zero-Wakeup Native Cinema Player
#if MyAppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
; Restrict x64 installer strictly to x86-64 Windows so Windows 11 ARM64 users
; are guided to install native Saker-Setup-*-arm64.exe instead of emulated x64.
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
#endif
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ChangesAssociations=yes
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
DisableProgramGroupPage=yes
CloseApplications=yes
CloseApplicationsFilter=saker.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "associate"; Description: "Register Saker as a Windows Default Video Player (MP4, MKV, MOV, WEBM, AVI, etc.)"; GroupDescription: "Windows Integration:"

[Files]
Source: "{#ReleaseDir}\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\native\win-{#MyAppArch}\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MyAppExeName}"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MyAppExeName}"; ValueType: string; ValueName: "Path"; ValueData: "{app}"; Flags: uninsdeletekey

; ProgID uses Icon #1 (saker-file.ico) for Explorer media thumbnails/icons
Root: HKA; Subkey: "Software\Classes\{#MyAppProgId}"; ValueType: string; ValueName: ""; ValueData: "Saker Media File"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\{#MyAppProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"",1"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\{#MyAppProgId}\shell\open"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\{#MyAppProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: associate

Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"",1"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: associate

Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Zero-wakeup, zero-copy 4K HDR native cinema player built with Rust, Zed GPUI & libmpv."; Tasks: associate
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: "Software\{#MyAppName}\Capabilities"; Flags: uninsdeletevalue; Tasks: associate

#define RegisterExt(str Ext) \
  "Root: HKA; Subkey: ""Software\" + MyAppName + "\Capabilities\FileAssociations""; ValueType: string; ValueName: """ + Ext + """; ValueData: """ + MyAppProgId + """; Tasks: associate" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\" + Ext + "\OpenWithProgids""; ValueType: none; ValueName: """ + MyAppProgId + """; Flags: uninsdeletevalue; Tasks: associate" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\Applications\" + MyAppExeName + "\SupportedTypes""; ValueType: string; ValueName: """ + Ext + """; ValueData: """"; Tasks: associate" + NewLine

#emit RegisterExt(".mp4")
#emit RegisterExt(".mkv")
#emit RegisterExt(".avi")
#emit RegisterExt(".mov")
#emit RegisterExt(".wmv")
#emit RegisterExt(".flv")
#emit RegisterExt(".webm")
#emit RegisterExt(".m4v")
#emit RegisterExt(".ts")
#emit RegisterExt(".m2ts")
#emit RegisterExt(".mts")
#emit RegisterExt(".mpg")
#emit RegisterExt(".mpeg")
#emit RegisterExt(".vob")
#emit RegisterExt(".3gp")
#emit RegisterExt(".ogv")
#emit RegisterExt(".rmvb")
#emit RegisterExt(".mp3")
#emit RegisterExt(".flac")
#emit RegisterExt(".wav")
#emit RegisterExt(".aac")
#emit RegisterExt(".ogg")
#emit RegisterExt(".m4a")
#emit RegisterExt(".opus")

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#MyAppExeName}"; Flags: nowait skipifnotsilent; Check: ShouldRelaunchAfterSilentUpdate
Filename: "ms-settings:defaultapps?registeredAppUser={#MyAppName}"; Description: "Open Windows Default Apps settings to set Saker as default"; Flags: shellexec postinstall skipifsilent unchecked; Tasks: associate

[Code]
function ShouldRelaunchAfterSilentUpdate: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;
