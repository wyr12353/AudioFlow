; AudioFlow Windows Installer (Inno Setup 6.3+; verified with 7.1.1)
; Build: ISCC.exe /DAPP_VERSION=0.6.6 installer\audioflow.iss

#ifndef APP_VERSION
  #define APP_VERSION "0.6.6"
#endif
; Numeric quad for VersionInfoVersion; pre-release tags ("0.7.0-rc1") must
; still pass a numeric value here.
#ifndef APP_VERSION_QUAD
  #define APP_VERSION_QUAD APP_VERSION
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
VersionInfoVersion={#APP_VERSION_QUAD}.0
DefaultDirName={localappdata}\AudioFlow
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableDirPage=yes
UsePreviousAppDir=no
ArchitecturesAllowed=x64os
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
; Remove the executable/uninstaller/scripts of a previous per-user install so
; stale binaries cannot be launched or execute privileged scripts later.
; The previous AudioFlowApo.dll is intentionally kept: an endpoint may still
; reference it until the user runs "Install / Repair" in the new build.
Type: files; Name: "{localappdata}\AudioFlow\audioflow.exe"
Type: files; Name: "{localappdata}\AudioFlow\audioflow-apo-host.exe"
Type: files; Name: "{localappdata}\AudioFlow\native\endpoint-manager.ps1"

[Files]
Source: "..\target\dist\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\dist\AudioFlowApo.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist uninsneveruninstall
Source: "..\target\dist\audioflow-apo-host.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\target\dist\native\endpoint-manager.ps1"; DestDir: "{app}\native"; Flags: ignoreversion skipifsourcedoesntexist uninsneveruninstall

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\audioflow-apo-host.exe"; Parameters: "--uninstall-startup"; Flags: runhidden waituntilterminated skipifdoesntexist; RunOnceId: "StopApoHost"
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\native\endpoint-manager.ps1"" -Action RestoreAll -RestartAudio"; Flags: runhidden waituntilterminated skipifdoesntexist; RunOnceId: "RestoreApoEndpoints"

[Registry]
Root: HKCU; Subkey: "Software\AudioFlow"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletekey
; Remove the legacy NSIS uninstall entry so only the Inno Setup uninstall record remains.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow"; Flags: deletekey

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
  HostPath: String;
begin
  Result := '';
  HostPath := ExpandConstant('{app}\audioflow-apo-host.exe');
  if FileExists(HostPath) then
    Exec(HostPath, '--stop-running', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);

  { Stop a running copy from a previous install location so its single-instance
    mutex is released before the new build starts. }
  Exec(
    ExpandConstant('{sys}\taskkill.exe'),
    '/F /IM audioflow.exe',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode);

  { audiodg keeps the previous APO DLL loaded. Only when an AudioFlow APO is
    registered do we need elevation to restart audiodg; a normal per-user
    install without soft EQ never prompts for UAC or interrupts audio. }
  if RegKeyExists(HKLM,
      'SOFTWARE\Classes\CLSID\{92d74466-9ce1-4a7d-a05a-40732cb1898f}\InprocServer32') then
    ShellExec(
      'runas',
      ExpandConstant('{sys}\taskkill.exe'),
      '/F /IM audiodg.exe',
      '',
      SW_HIDE,
      ewWaitUntilTerminated,
      ResultCode);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  OldValue: String;
begin
  if CurStep = ssPostInstall then
  begin
    { Keep the user's autostart choice pointing at the current per-user install. }
    if RegQueryStringValue(HKCU,
        'Software\Microsoft\Windows\CurrentVersion\Run',
        'AudioFlow', OldValue) then
      RegWriteStringValue(HKCU,
        'Software\Microsoft\Windows\CurrentVersion\Run',
        'AudioFlow',
        '"' + ExpandConstant('{app}\audioflow.exe') + '" --minimized');

    { Best-effort cleanup of the obsolete Equalizer APO include from older
      releases. A per-user install usually cannot write under Program Files,
      so never make this fatal (unlike an [InstallDelete] entry). }
    DeleteFile(ExpandConstant('{commonpf64}\EqualizerAPO\config\audioflow.txt'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { The APO DLL and its endpoint manager are kept by Inno so that an
      unelevated/silent uninstall cannot delete a DLL that is still registered
      or still referenced by an endpoint. Remove them here only when the
      uninstall run step restored every endpoint and unregistered the APO. }
    if (not RegKeyExists(HKLM,
          'SOFTWARE\Classes\CLSID\{92d74466-9ce1-4a7d-a05a-40732cb1898f}\InprocServer32'))
        and (not RegKeyExists(HKLM,
          'SOFTWARE\AudioFlow\ApoProbe\Endpoints')) then
    begin
      DeleteFile(ExpandConstant('{app}\AudioFlowApo.dll'));
      DeleteFile(ExpandConstant('{app}\native\endpoint-manager.ps1'));
      RemoveDir(ExpandConstant('{app}\native'));
    end;
  end;
end;
