!include "nsDialogs.nsh"
!include "LogicLib.nsh"

Var AssocDialog
Var CbPdf
Var CbCsv
Var CbXlsx
Var CbDocx
Var CbTxt
Var StatePdf
Var StateCsv
Var StateXlsx
Var StateDocx
Var StateTxt

!macro RegisterGlintAssoc EXT PROGID DESC
  WriteRegStr SHCTX "Software\Classes\${PROGID}" "" "${DESC}"
  WriteRegStr SHCTX "Software\Classes\${PROGID}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "Software\Classes\${PROGID}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  ; Register under OpenWithProgids ONLY — never overwrite the extension's (Default) or UserChoice
  WriteRegStr SHCTX "Software\Classes\${EXT}\OpenWithProgids" "${PROGID}" ""
  WriteRegStr SHCTX "Software\Glint\Capabilities\FileAssociations" "${EXT}" "${PROGID}"
!macroend

!macro UnregisterGlintAssoc EXT PROGID
  DeleteRegKey SHCTX "Software\Classes\${PROGID}"
  DeleteRegValue SHCTX "Software\Classes\${EXT}\OpenWithProgids" "${PROGID}"
  DeleteRegValue SHCTX "Software\Glint\Capabilities\FileAssociations" "${EXT}"
!macroend

Function PageFileAssoc
  ${If} ${Silent}
    Abort
  ${EndIf}

  !insertmacro MUI_HEADER_TEXT "Optional File Associations" "Choose file types to register with Glint (does not change your current default apps)."

  nsDialogs::Create 1018
  Pop $AssocDialog
  ${If} $AssocDialog == error
    Abort
  ${EndIf}

  ${NSD_CreateLabel} 0 0 100% 24u "Select file types to add Glint to the Windows 'Open with' menu and Default Apps settings. Your existing default apps will NOT be changed."
  Pop $0

  ${NSD_CreateCheckbox} 8u 30u 90% 12u "PDF documents (.pdf)"
  Pop $CbPdf
  ${NSD_Check} $CbPdf

  ${NSD_CreateCheckbox} 8u 46u 90% 12u "CSV / TSV data files (.csv)"
  Pop $CbCsv
  ${NSD_Check} $CbCsv

  ${NSD_CreateCheckbox} 8u 62u 90% 12u "Excel workbooks (.xlsx)"
  Pop $CbXlsx
  ${NSD_Check} $CbXlsx

  ${NSD_CreateCheckbox} 8u 78u 90% 12u "Word documents (.docx)"
  Pop $CbDocx
  ${NSD_Check} $CbDocx

  ${NSD_CreateCheckbox} 8u 94u 90% 12u "Plain text files (.txt)"
  Pop $CbTxt
  ${NSD_Check} $CbTxt

  nsDialogs::Show
FunctionEnd

Function PageFileAssocLeave
  ${NSD_GetState} $CbPdf $StatePdf
  ${NSD_GetState} $CbCsv $StateCsv
  ${NSD_GetState} $CbXlsx $StateXlsx
  ${NSD_GetState} $CbDocx $StateDocx
  ${NSD_GetState} $CbTxt $StateTxt

  ; Register application entry for Windows "Open with" & Default Apps
  WriteRegStr SHCTX "Software\Classes\Applications\${MAINBINARYNAME}.exe\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr SHCTX "Software\Glint\Capabilities" "ApplicationName" "Glint"
  WriteRegStr SHCTX "Software\Glint\Capabilities" "ApplicationDescription" "Lightweight read-only universal file viewer"
  WriteRegStr SHCTX "Software\RegisteredApplications" "Glint" "Software\Glint\Capabilities"

  ${If} $StatePdf == ${BST_CHECKED}
    !insertmacro RegisterGlintAssoc ".pdf" "Glint.pdf" "PDF Document (Glint)"
  ${Else}
    !insertmacro UnregisterGlintAssoc ".pdf" "Glint.pdf"
  ${EndIf}

  ${If} $StateCsv == ${BST_CHECKED}
    !insertmacro RegisterGlintAssoc ".csv" "Glint.csv" "CSV Data File (Glint)"
  ${Else}
    !insertmacro UnregisterGlintAssoc ".csv" "Glint.csv"
  ${EndIf}

  ${If} $StateXlsx == ${BST_CHECKED}
    !insertmacro RegisterGlintAssoc ".xlsx" "Glint.xlsx" "Excel Workbook (Glint)"
  ${Else}
    !insertmacro UnregisterGlintAssoc ".xlsx" "Glint.xlsx"
  ${EndIf}

  ${If} $StateDocx == ${BST_CHECKED}
    !insertmacro RegisterGlintAssoc ".docx" "Glint.docx" "Word Document (Glint)"
  ${Else}
    !insertmacro UnregisterGlintAssoc ".docx" "Glint.docx"
  ${EndIf}

  ${If} $StateTxt == ${BST_CHECKED}
    !insertmacro RegisterGlintAssoc ".txt" "Glint.txt" "Text Document (Glint)"
  ${Else}
    !insertmacro UnregisterGlintAssoc ".txt" "Glint.txt"
  ${EndIf}

  ; Notify Windows Explorer of updated OpenWithProgids
  System::Call 'Shell32::SHChangeNotify(i 0x8000000, i 0, i 0, i 0)'
FunctionEnd

!macro NSIS_HOOK_PREFINISHPAGE
  Page custom PageFileAssoc PageFileAssocLeave
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro UnregisterGlintAssoc ".pdf" "Glint.pdf"
  !insertmacro UnregisterGlintAssoc ".csv" "Glint.csv"
  !insertmacro UnregisterGlintAssoc ".xlsx" "Glint.xlsx"
  !insertmacro UnregisterGlintAssoc ".docx" "Glint.docx"
  !insertmacro UnregisterGlintAssoc ".txt" "Glint.txt"
  DeleteRegKey SHCTX "Software\Classes\Applications\${MAINBINARYNAME}.exe"
  DeleteRegKey SHCTX "Software\Glint\Capabilities"
  DeleteRegKey /ifempty SHCTX "Software\Glint"
  DeleteRegValue SHCTX "Software\RegisteredApplications" "Glint"
  System::Call 'Shell32::SHChangeNotify(i 0x8000000, i 0, i 0, i 0)'
!macroend
