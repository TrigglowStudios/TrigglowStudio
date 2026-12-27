; Install to %LOCALAPPDATA%\Trigglow instead of electron-builder's default %LOCALAPPDATA%\Programs\<package name>
; (which came out as "@trigglowdesktop" from the scoped package name).
!macro customInit
  StrCpy $INSTDIR "$LOCALAPPDATA\Trigglow"
!macroend

; An update takes the program away for a moment, and Windows would keep a blank icon for it in the taskbar.
!macro customInstall
  ; SHCNE_UPDATEITEM of each shortcut, by its path, and SHCNE_ASSOCCHANGED, both without waiting for later.
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x1005, w "$newStartMenuLink", p 0)'
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x1005, w "$newDesktopLink", p 0)'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
!macroend
