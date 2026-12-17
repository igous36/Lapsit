; Installer hooks: language picker that defaults to Simplified Chinese

Var /GLOBAL ArtikitSavedLang

!macroundef MUI_LANGDLL_DISPLAY
!macro MUI_LANGDLL_DISPLAY
  ReadRegStr $ArtikitSavedLang HKCU "${MANUPRODUCTKEY}" "Installer Language"
  ${If} $ArtikitSavedLang != ""
    StrCpy $LANGUAGE $ArtikitSavedLang
  ${Else}
    StrCpy $LANGUAGE ${LANG_SIMPCHINESE}
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode != 1
      LangDLL::LangDialog "安装语言 / Installer Language" "请选择安装程序的语言。$\r$\nPlease select a language." A ${MUI_LANGDLL_LANGUAGES} ""
      Pop $LANGUAGE
      ${If} $LANGUAGE == "cancel"
        Abort
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "Installer Language" $LANGUAGE
!macroend
