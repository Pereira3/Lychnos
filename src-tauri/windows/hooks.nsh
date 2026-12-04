; Lychnos installer hooks (included by Tauri's NSIS installer; see tauri.conf.json → bundle.windows.nsis).
;
; When Lychnos is uninstalled, ask whether to also delete the user's data (chats, models, settings).
; - Never during updates (/UPDATE): updates must keep everything.
; - Silent/passive uninstalls keep the data, unless /DELETEAPPDATA is given.
; - Ticking the uninstaller's "Delete the application data" box also means "delete everything".
; The deleting itself is done by Lychnos (lychnos.exe --remove-data), which only touches a folder marked
; as Lychnos's (".lychnos"), only deletes what Lychnos created, and never follows folder links
; (e.g. a models folder shared with another app), at any depth.
; This runs before the program files are removed, while lychnos.exe still exists.

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ; The data can't be deleted while Lychnos (and its engine) is running.
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

    ClearErrors
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --data-status' $R8
    ${IfNot} ${Errors}
    ${AndIf} $R8 == 0
      StrCpy $R7 0
      ${If} $DeleteAppDataCheckboxState = 1
        StrCpy $R7 1
      ${ElseIf} $PassiveMode <> 1
        ${If} ${Cmd} `MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Do you also want to delete your Lychnos data?$\r$\n$\r$\nThis includes all your chats, downloaded AI models and settings.$\r$\n$\r$\nIf you are reinstalling or upgrading Lychnos, choose No.$\r$\n$\r$\nYes: delete everything (cannot be undone).$\r$\nNo: keep it, so Lychnos finds your chats and models again next time." /SD IDNO IDYES`
          StrCpy $R7 1
        ${EndIf}
      ${EndIf}

      ${If} $R7 = 1
        ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --remove-data' $R8
        ${If} $R8 != 0
          MessageBox MB_OK|MB_ICONEXCLAMATION "Some Lychnos data could not be deleted. You can remove the LychnosData folder by hand." /SD IDOK
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
