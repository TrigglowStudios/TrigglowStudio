; What the Electron one's does (the folder), and:
!include "${PROJECT_DIR}\installer.nsh"

; An update takes the program away for a moment, and Windows keeps a blank icon for it in the taskbar: the shortcuts
; take theirs from a file. Only those there are: who removed one doesn't get it back.
!macro iconFromFile LINK
  ${if} ${FileExists} "${LINK}"
    CreateShortCut "${LINK}" "$appExe" "" "$INSTDIR\assets\icon.ico" 0 "" "" "${APP_DESCRIPTION}"
    WinShell::SetLnkAUMI "${LINK}" "${APP_ID}"
  ${endif}
!macroend
!macro customInstall
  !insertmacro iconFromFile "$newStartMenuLink"
  !insertmacro iconFromFile "$newDesktopLink"
!macroend
