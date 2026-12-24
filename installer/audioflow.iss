; AudioFlow Windows Installer (Inno Setup 6.3+; verified with 7.1.1)
; Build: ISCC.exe /DAPP_VERSION=0.6.7 installer\audioflow.iss

#ifndef APP_VERSION
  #define APP_VERSION "0.6.7"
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
Name: "chinesetraditional"; MessagesFile: "languages\ChineseTraditional.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "korean"; MessagesFile: "languages\Korean.isl"

[InstallDelete]
; Clean up the uninstaller left by the legacy NSIS-based installer.
Type: files; Name: "{app}\uninstall.exe"
; Do not pre-delete the app/host/script: if a later step aborts (e.g. the APO
; DLL is still loaded), the previous working install must remain intact. The
; running app is stopped in PrepareToInstall and files are overwritten below.

[Files]
Source: "..\target\dist\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\dist\AudioFlowApo.dll"; DestDir: "{app}"; DestName: "AudioFlowApo-{#APP_VERSION}.dll"; Flags: skipifsourcedoesntexist uninsneveruninstall; Check: ApoDllNeedsInstall
; Expose the source DLL to [Code] so PrepareToInstall can avoid stopping audiodg
; when the already-installed engine DLL is byte-identical.
Source: "..\target\dist\AudioFlowApo.dll"; Flags: dontcopy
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
var
  ApoDllNeedsReplace: Boolean;

function InitializeSetup(): Boolean;
begin
  ApoDllNeedsReplace := True;
  Result := True;
end;

function ApoDllNeedsInstall: Boolean;
begin
  Result := ApoDllNeedsReplace;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
  HostPath: String;
  ApoSource: String;
  ApoTarget: String;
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

  { The engine is installed under a versioned file name, so a normal version
    update never replaces the DLL audiodg has loaded. A same-version rebuild
    reuses the name: if the content actually changed, audiodg has to release
    the old DLL first. If the content is identical, skip the [Files] copy
    entirely so a loaded DLL never causes a replace error. }
  ApoTarget := ExpandConstant('{app}\AudioFlowApo-{#APP_VERSION}.dll');
  if FileExists(ApoTarget) then
  begin
    ExtractTemporaryFile('AudioFlowApo.dll');
    ApoSource := ExpandConstant('{tmp}\AudioFlowApo.dll');
    if FileExists(ApoSource) and
        (GetSHA256OfFile(ApoSource) = GetSHA256OfFile(ApoTarget)) then
    begin
      ApoDllNeedsReplace := False;
    end
    else if not ShellExec(
        'runas',
        ExpandConstant('{sys}\taskkill.exe'),
        '/F /IM audiodg.exe',
        '',
        SW_HIDE,
        ewWaitUntilTerminated,
        ResultCode) then
    begin
      Result := 'AudioFlow DSP is loaded by Windows Audio (audiodg.exe) ' +
        'and must be restarted to replace the engine. Administrator ' +
        'permission was not granted; installation was cancelled.';
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  OldValue: String;
  ResultCode: Integer;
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

    { audiodg runs as LOCAL SERVICE and loads the APO from this per-user
      directory. Copying the DLL resets its explicit ACE, so restore the read
      grant after every install/update (the app also does this on Repair). }
    if FileExists(ExpandConstant('{app}\AudioFlowApo-{#APP_VERSION}.dll')) then
      Exec(ExpandConstant('{sys}\icacls.exe'),
        '"' + ExpandConstant('{app}\AudioFlowApo-{#APP_VERSION}.dll') + '" /grant *S-1-5-19:(RX)',
        '', SW_HIDE, ewWaitUntilTerminated, ResultCode);

    { Best-effort cleanup of the obsolete Equalizer APO include from older
      releases. A per-user install usually cannot write under Program Files,
      so never make this fatal (unlike an [InstallDelete] entry). }
    DeleteFile(ExpandConstant('{commonpf64}\EqualizerAPO\config\audioflow.txt'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  FindRec: TFindRec;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { The APO DLLs and their endpoint manager are kept by Inno so that an
      unelevated/silent uninstall cannot delete a DLL that is still registered
      or still referenced by an endpoint. Remove them here only when the
      uninstall run step restored every endpoint and unregistered the APO. }
    if (not RegKeyExists(HKLM,
          'SOFTWARE\Classes\CLSID\{92d74466-9ce1-4a7d-a05a-40732cb1898f}\InprocServer32'))
        and (not RegKeyExists(HKLM,
          'SOFTWARE\AudioFlow\ApoProbe\Endpoints')) then
    begin
      { Versioned engine DLLs from every previous update. }
      if FindFirst(ExpandConstant('{app}\AudioFlowApo-*.dll'), FindRec) then
      try
        repeat
          DeleteFile(ExpandConstant('{app}\') + FindRec.Name);
        until not FindNext(FindRec);
      finally
        FindClose(FindRec);
      end;
      DeleteFile(ExpandConstant('{app}\AudioFlowApo.dll'));
      DeleteFile(ExpandConstant('{app}\native\endpoint-manager.ps1'));
      RemoveDir(ExpandConstant('{app}\native'));
    end;
  end;
end;
