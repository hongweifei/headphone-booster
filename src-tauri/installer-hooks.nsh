; Tauri 2 NSIS installer hooks.
; Included by tauri.conf.json -> bundle.windows.nsis.installerHooks.
;
; The uninstaller keeps the user data directory (%APPDATA%\com.lo.headphonebooster)
; so settings and logs survive a reinstall or uninstall.
; Tauri 2 has no createDesktopShortcut option; the finish page only creates a
; desktop shortcut when its checkbox is ticked. Remove that checkbox so the
; installer never offers a desktop shortcut.

!macro NSIS_HOOK_PREFINISHPAGE
  !undef MUI_FINISHPAGE_SHOWREADME
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Remove the autostart entry written by tauri-plugin-autostart
  ; (HKCU\Software\Microsoft\Windows\CurrentVersion\Run, value "Headphone Booster").
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Headphone Booster"
!macroend