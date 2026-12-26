; AudioFlow Windows Installer (Inno Setup 6.3+; CI pinned to 6.7.1)
; Build: ISCC.exe /DAPP_VERSION=0.8.0 /DAPP_ARCH=x64 installer\audioflow.iss
;        ISCC.exe /DAPP_VERSION=0.8.0 /DAPP_ARCH=arm64 installer\audioflow.iss

#ifndef APP_VERSION
  #define APP_VERSION "0.8.0"
#endif
; Numeric quad for VersionInfoVersion; pre-release tags ("0.8.0-rc1") must
; still pass a numeric value here.
#ifndef APP_VERSION_QUAD
  #define APP_VERSION_QUAD APP_VERSION
#endif
#ifndef APP_ARCH
  #define APP_ARCH "x64"
#endif
#ifndef DIST_DIR
  #define DIST_DIR "..\target\dist"
#endif
#if APP_ARCH == "arm64"
  #define APP_INNO_ARCH "arm64"
#elif APP_ARCH == "x64"
  #define APP_INNO_ARCH "x64os"
#else
  #error Unsupported APP_ARCH (expected "x64" or "arm64")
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
ArchitecturesAllowed={#APP_INNO_ARCH}
ArchitecturesInstallIn64BitMode={#APP_INNO_ARCH}
PrivilegesRequired=lowest
OutputDir=out
OutputBaseFilename=AudioFlow_{#APP_VERSION}_{#APP_ARCH}-setup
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

[CustomMessages]
english.ApoReplaceElevationCancelled=AudioFlow DSP is currently loaded by Windows Audio (audiodg.exe) and must be restarted to replace the engine. Administrator permission was not granted; installation was cancelled.
chinesesimplified.ApoReplaceElevationCancelled=AudioFlow DSP 正被 Windows 音频服务 (audiodg.exe) 加载，需要重启该服务以替换引擎。未获得管理员授权，安装已取消。
chinesetraditional.ApoReplaceElevationCancelled=AudioFlow DSP 正由 Windows 音訊服務 (audiodg.exe) 載入，需要重新啟動該服務以替換引擎。未取得管理員授權，安裝已取消。
german.ApoReplaceElevationCancelled=AudioFlow DSP ist derzeit im Windows-Audiodienst (audiodg.exe) geladen und muss neu gestartet werden, um die Engine zu ersetzen. Administratorrechte wurden nicht erteilt; die Installation wurde abgebrochen.
french.ApoReplaceElevationCancelled=AudioFlow DSP est actuellement chargé par le service audio Windows (audiodg.exe) et doit être redémarré pour remplacer le moteur. L’autorisation administrateur n’a pas été accordée ; l’installation a été annulée.
spanish.ApoReplaceElevationCancelled=AudioFlow DSP está cargado actualmente por el servicio de audio de Windows (audiodg.exe) y debe reiniciarse para reemplazar el motor. No se concedió permiso de administrador; la instalación se canceló.
japanese.ApoReplaceElevationCancelled=AudioFlow DSP は Windows オーディオサービス (audiodg.exe) によって読み込まれているため、エンジンを置き換えるには再起動が必要です。管理者権限が許可されなかったため、インストールを中止しました。
korean.ApoReplaceElevationCancelled=AudioFlow DSP가 Windows 오디오 서비스(audiodg.exe)에 로드되어 있어 엔진을 교체하려면 재시작이 필요합니다. 관리자 권한이 허용되지 않아 설치가 취소되었습니다.

[InstallDelete]
; Clean up the uninstaller left by the legacy NSIS-based installer.
Type: files; Name: "{app}\uninstall.exe"
; Do not pre-delete the app/host/script: if a later step aborts (e.g. the APO
; DLL is still loaded), the previous working install must remain intact. The
; running app is stopped in PrepareToInstall and files are overwritten below.

[Files]
Source: "{#DIST_DIR}\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DIST_DIR}\AudioFlowApo.dll"; DestDir: "{app}"; DestName: "AudioFlowApo-{#APP_VERSION}.dll"; Flags: skipifsourcedoesntexist uninsneveruninstall; Check: ApoDllNeedsInstall
; Expose the source DLL to [Code] so PrepareToInstall can avoid stopping audiodg
; when the already-installed engine DLL is byte-identical.
Source: "{#DIST_DIR}\AudioFlowApo.dll"; Flags: dontcopy
Source: "{#DIST_DIR}\audioflow-apo-host.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#DIST_DIR}\native\endpoint-manager.ps1"; DestDir: "{app}\native"; Flags: ignoreversion skipifsourcedoesntexist uninsneveruninstall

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

  { The staged engine DLL in the install directory uses a versioned file name.
    Current installs register a verified copy under %ProgramData%\AudioFlow\APO,
    while legacy installs may still have audiodg.exe holding the staged DLL.
    Skip overwriting if byte-identical; otherwise stop audiodg before replacing. }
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
      Result := ExpandConstant('{cm:ApoReplaceElevationCancelled}');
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

    { Current installs register a verified copy of the APO under
      %ProgramData%\AudioFlow\APO, but granting LOCAL SERVICE read/execute on
      the staged DLL in the install directory keeps legacy registrations and
      in-place repair paths readable by audiodg. }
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
