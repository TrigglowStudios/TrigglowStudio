; Install to %LOCALAPPDATA%\Trigglow instead of electron-builder's default %LOCALAPPDATA%\Programs\<package name>
; (which came out as "@trigglowdesktop" from the scoped package name).
!macro customInit
  StrCpy $INSTDIR "$LOCALAPPDATA\Trigglow"
!macroend

; An update takes the program away for a moment, and Windows would keep a blank icon for it in the taskbar.
!macro customInstall
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)' ; SHCNE_ASSOCCHANGED
!macroend
