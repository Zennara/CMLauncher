Unicode True
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!ifndef PRODUCT_ID
!define PRODUCT_ID "CMLauncher"
!endif
!ifndef APP_TITLE
!define APP_TITLE "CMLauncher"
!endif

Name "${APP_TITLE}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT_ID}"
InstallDirRegKey HKCU "Software\${PRODUCT_ID}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "${ICON}"
UninstallIcon "${ICON}"
BrandingText "CMLauncher"
ShowInstDetails show
ShowUninstDetails show

!define MUI_ABORTWARNING
!ifdef ONLINE
SilentInstall silent
!else
!define MUI_FINISHPAGE_RUN "$INSTDIR\cmlauncher.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open CMLauncher"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!endif
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!macro SetupLock
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\${PRODUCT_ID}.Setup") p .r0 ?e'
    Pop $1
    ${If} $0 == 0
    ${OrIf} $1 == 183
        MessageBox MB_OK|MB_ICONEXCLAMATION "Another CMLauncher setup is already running. Finish it before continuing." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
!macroend

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "This installer requires 64-bit Windows." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    SetRegView 64
    !insertmacro SetupLock
FunctionEnd

Function un.onInit
    SetRegView 64
    !insertmacro SetupLock
FunctionEnd

!ifdef ONLINE
Section "CMLauncher Setup"
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File "${PACKAGE}/cmlauncher.exe"
    WriteUninstaller "$PLUGINSDIR\Uninstall.exe"
    ExecWait '"$PLUGINSDIR\cmlauncher.exe" --setup-online ${PRODUCT_ID} "$PLUGINSDIR\Uninstall.exe" "$SMPROGRAMS" "$DESKTOP"' $0
    SetErrorLevel $0
SectionEnd
!else
Section "CMLauncher (required)" APP
    SectionIn RO
    ReadRegStr $0 HKCU "Software\${PRODUCT_ID}" "InstallDir"
    ${If} $0 != ""
    ${AndIf} $0 != $INSTDIR
        MessageBox MB_OK|MB_ICONSTOP "CMLauncher is already registered in $0.$\r$\nUse that folder, or uninstall it before choosing another location." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    InitPluginsDir
    SetOutPath "$PLUGINSDIR\package"
    File /r "${PACKAGE}/*"
    DetailPrint "Installing and verifying CMLauncher..."
    nsExec::ExecToStack '"$PLUGINSDIR\package\cmlauncher.exe" --install-headless "$PLUGINSDIR\package" "$INSTDIR"'
    Pop $0
    Pop $1
    ${If} $0 != 0
        MessageBox MB_OK|MB_ICONSTOP "Setup could not finish. Close CMLauncher and try again.$\r$\n$\r$\n$1" /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    SetOutPath "$INSTDIR"
    nsExec::ExecToStack '"$PLUGINSDIR\package\cmlauncher.exe" --installer-shortcuts "$INSTDIR" "$SMPROGRAMS\${APP_TITLE}.lnk"'
    Pop $0
    Pop $1
    ${If} $0 != 0
        MessageBox MB_OK|MB_ICONSTOP "Shortcut setup failed. Run this installer again to finish.$\r$\n$\r$\n$1" /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKCU "Software\${PRODUCT_ID}" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "DisplayName" "${APP_TITLE}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "Publisher" "CMLauncher"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}" "NoRepair" 1
SectionEnd

Section /o "Desktop shortcut" DESKTOP
    nsExec::ExecToStack '"$PLUGINSDIR\package\cmlauncher.exe" --installer-shortcuts "$INSTDIR" "$DESKTOP\${APP_TITLE}.lnk"'
    Pop $0
    Pop $1
    ${If} $0 != 0
        MessageBox MB_OK|MB_ICONEXCLAMATION "The desktop shortcut could not be created.$\r$\n$1" /SD IDOK
    ${EndIf}
SectionEnd

Section /o "Add CMLauncher to Steam" STEAM
    ; The launcher asks which Steam account to use and collects restart permission.
    ExecWait '"$INSTDIR\cmlauncher.exe" --setup-steam'
SectionEnd
!endif

Section "Uninstall"
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File /oname=cmlauncher-maintenance.exe "${PACKAGE}/cmlauncher.exe"
    nsExec::ExecToStack '"$PLUGINSDIR\cmlauncher-maintenance.exe" --uninstall-headless "$INSTDIR"'
    Pop $0
    Pop $1
    ${If} $0 != 0
        MessageBox MB_OK|MB_ICONSTOP "Close CMLauncher and try uninstalling again.$\r$\n$\r$\n$1" /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    ReadRegStr $0 HKCU "Software\${PRODUCT_ID}" "InstallDir"
    ${If} $0 == $INSTDIR
        DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}"
        DeleteRegKey HKCU "Software\${PRODUCT_ID}"
    ${EndIf}
    Delete "$INSTDIR\Uninstall.exe"
    !include "${EMPTY_DIRS}"
SectionEnd
