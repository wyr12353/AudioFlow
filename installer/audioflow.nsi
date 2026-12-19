; AudioFlow Windows NSIS Installer (GPUI Native Edition)
!include "MUI2.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.6.2"
!endif

Name "AudioFlow ${APP_VERSION}"
OutFile "out\AudioFlow_${APP_VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\AudioFlow"
InstallDirRegKey HKCU "Software\AudioFlow" "InstallDir"
RequestExecutionLevel user
Unicode True
SetCompressor /SOLID lzma

!define MUI_ICON "..\assets\icons\icon.ico"
!define MUI_UNICON "..\assets\icons\icon.ico"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "..\assets\icons\nsis-header.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP "..\assets\icons\nsis-sidebar.bmp"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\audioflow.exe"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  SetOutPath "$INSTDIR"
  File "..\target\release\audioflow.exe"

  WriteRegStr HKCU "Software\AudioFlow" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow" "DisplayName" "AudioFlow"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow" "Publisher" "AudioFlow"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow" "DisplayIcon" "$INSTDIR\audioflow.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""

  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\AudioFlow"
  CreateShortCut "$SMPROGRAMS\AudioFlow\AudioFlow.lnk" "$INSTDIR\audioflow.exe" "" "$INSTDIR\audioflow.exe" 0
  CreateShortCut "$DESKTOP\AudioFlow.lnk" "$INSTDIR\audioflow.exe" "" "$INSTDIR\audioflow.exe" 0
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\audioflow.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\AudioFlow\AudioFlow.lnk"
  RMDir "$SMPROGRAMS\AudioFlow"
  Delete "$DESKTOP\AudioFlow.lnk"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AudioFlow"
  DeleteRegKey HKCU "Software\AudioFlow"
SectionEnd
