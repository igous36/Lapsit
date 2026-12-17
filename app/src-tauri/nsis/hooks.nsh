; Installer hooks: language picker on the welcome page, defaulting to Simplified Chinese

!include LogicLib.nsh
!include FileFunc.nsh
!include WordFunc.nsh

Var /GLOBAL ArtikitLang
Var /GLOBAL ArtikitArgs
Var /GLOBAL ArtikitLangList

!macroundef MUI_LANGDLL_DISPLAY
!macro MUI_LANGDLL_DISPLAY
  ${GetParameters} $ArtikitArgs
  ClearErrors
  ${GetOptions} $ArtikitArgs "/LANG=" $ArtikitLang
  ${If} ${Errors}
    ReadRegStr $ArtikitLang HKCU "${MANUPRODUCTKEY}" "Installer Language"
  ${EndIf}
  ${If} $ArtikitLang == ""
    StrCpy $ArtikitLang 2052
  ${EndIf}
  StrCpy $LANGUAGE $ArtikitLang
!macroend

!define MUI_PAGE_CUSTOMFUNCTION_SHOW ArtikitWelcomeShow

Function ArtikitWelcomeShow
  ${NSD_CreateLabel} 120u 176u 58u 12u "语言 / Language"
  Pop $0
  SetCtlColors $0 "" transparent
  System::Call "user32::SetWindowPos(p r0, p 0, i 0, i 0, i 0, i 0, i 3)"
  ${NSD_CreateDropList} 180u 173u 96u 60u ""
  Pop $ArtikitLangList
  System::Call "user32::SetWindowPos(p $ArtikitLangList, p 0, i 0, i 0, i 0, i 0, i 3)"
  ${NSD_CB_AddString} $ArtikitLangList "简体中文"
  ${NSD_CB_AddString} $ArtikitLangList "English"
  ${If} $LANGUAGE == 1033
    ${NSD_CB_SelectString} $ArtikitLangList "English"
  ${Else}
    ${NSD_CB_SelectString} $ArtikitLangList "简体中文"
  ${EndIf}
  ${NSD_OnChange} $ArtikitLangList ArtikitLangChange
FunctionEnd

Function ArtikitLangChange
  Pop $0
  ${NSD_GetText} $ArtikitLangList $0
  ${If} $0 == "English"
    StrCpy $1 1033
  ${Else}
    StrCpy $1 2052
  ${EndIf}
  ${If} $1 != $LANGUAGE
    ${GetParameters} $2
    ClearErrors
    ${GetOptions} $2 "/LANG=" $3
    ${IfNot} ${Errors}
      ${WordReplace} $2 "/LANG=$3" "" "+" $2
    ${EndIf}
    Exec '"$EXEPATH" $2 /LANG=$1'
    Quit
  ${EndIf}
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "Installer Language" $LANGUAGE
!macroend
