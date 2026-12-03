; Additions to the NSIS installer Tauri generates.

; The app keeps its data in %LOCALAPPDATA%\frameprint (`appDirectoriesOverride`
; in tauri.conf.json), not in the folder named after the identifier that the
; uninstaller's "Delete the application data" box removes. So that box also
; removes frameprint's own data: the logs and the WebView2 data. Never while
; updating, like the uninstaller's own clean-up.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$LOCALAPPDATA\frameprint\logs"
    RmDir /r "$LOCALAPPDATA\frameprint\EBWebView"
    RmDir "$LOCALAPPDATA\frameprint"
  ${EndIf}
!macroend
