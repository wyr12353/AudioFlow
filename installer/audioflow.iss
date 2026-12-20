; AudioFlow Windows Installer (Inno Setup 6)
; Build: ISCC.exe /DAPP_VERSION=0.6.6 installer\audioflow.iss

#ifndef APP_VERSION
  #define APP_VERSION "0.6.6"
#endif

#define AppName "AudioFlow"
#define AppExeName "audioflow.exe"
#define AppPublisher "AudioFlow"
#define AppId "{{7F6D2B1E-3C4A-4E8F-9B62-1D5A8C0E4F73}"

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#APP_VERSION}
AppVerName={#AppName} {#APP_VERSION}
AppPublisher={#AppPublisher}
VersionInfoVersion={#APP_VERSION}.0
DefaultDirName={localappdata}\AudioFlow
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
OutputDir=out
OutputBaseFilename=AudioFlow_{#APP_VERSION}_x64-setup
SetupIconFile=..\assets\icons\icon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
WizardImageFile=..\assets\icons\nsis-sidebar.bmp
; Ask Restart Manager to close a running AudioFlow before replacing files,
; but never relaunch it automatically after installation.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "languages\ChineseSimplified.isl"

[InstallDelete]
; Clean up the uninstaller left by the legacy NSIS-based installer.
Type: files; Name: "{app}\uninstall.exe"

[Files]
Source: "..\target\dist\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[Registry]
Root: HKCU; Subkey: "Software\AudioFlow"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletekey
; Remove the legacy NSIS uninstall entry so only the Inno Setup uninstall record remains.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow"; Flags: deletekey
