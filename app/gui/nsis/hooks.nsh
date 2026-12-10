; Optional user PATH setup (with CLI/headless usage guide) and uninstall cleanup.

Var AddToPathDialog
Var AddToPathCheckbox
Var AddToPathState

Function PagePathCreate
  Call SkipIfPassive
  !insertmacro MUI_HEADER_TEXT "Command-Line & Headless Mode" "Optional: run Plover-life from any terminal without opening the window."
  nsDialogs::Create 1018
  Pop $AddToPathDialog
  ${If} $AddToPathDialog == error
    Abort
  ${EndIf}

  ${NSD_CreateCheckbox} 0 8u 100% 14u "Add Plover-life to your user PATH (optional)"
  Pop $AddToPathCheckbox
  ${If} $AddToPathState == ${BST_CHECKED}
    ${NSD_Check} $AddToPathCheckbox
  ${EndIf}

  ${NSD_CreateLabel} 0 32u 100% 90u "When added to PATH, open any new terminal (PowerShell or CMD) and run:$\r$\n$\r$\n  plover-life console          Terminal setup screen (steno types with no window)$\r$\n  plover-life console help     List CLI commands (search, dicts, status...)$\r$\n$\r$\nLeave unchecked if you only plan to use the desktop window."
  Pop $0

  nsDialogs::Show
FunctionEnd

Function PagePathLeave
  ${NSD_GetState} $AddToPathCheckbox $AddToPathState
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  ${If} $AddToPathState == ${BST_CHECKED}
    nsExec::Exec 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -Command "$$d = \"$INSTDIR\".TrimEnd([char]92); $$p = [Environment]::GetEnvironmentVariable(\"Path\", \"User\"); $$items = @(); if ($$p) { $$items = $$p -split \";\" | Where-Object { $$_ -and ($$_.TrimEnd([char]92) -ine $$d) } }; [Environment]::SetEnvironmentVariable(\"Path\", (($$items + $$d) -join \";\"), \"User\")"'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Plover-life"
  nsExec::Exec 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -Command "$$d = \"$INSTDIR\".TrimEnd([char]92); $$p = [Environment]::GetEnvironmentVariable(\"Path\", \"User\"); if ($$p) { $$orig = @($$p -split \";\" | Where-Object { $$_ }); $$items = @($$orig | Where-Object { $$_.TrimEnd([char]92) -ine $$d }); if ($$items.Count -ne $$orig.Count) { [Environment]::SetEnvironmentVariable(\"Path\", ($$items -join \";\"), \"User\") } }"'
  ; Remove only our disposable WebView2 cache subfolder if EBWebView exists inside it.
  IfFileExists "$INSTDIR\webview\EBWebView\*.*" 0 +2
    RMDir /r "$INSTDIR\webview"
  RMDir "$INSTDIR"
!macroend
