; Continue updating the existing executable so pinned shortcuts still work.
Var LegacyInstallDir
!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $LegacyInstallDir SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\AirMesh" "InstallLocation"

  ${If} $LegacyInstallDir != ""
  ${AndIf} ${FileExists} "$LegacyInstallDir\airmesh.exe"
    ${If} $UpdateMode = 1
    ${OrIf} $INSTDIR == "$LOCALAPPDATA\Airpeer"
      StrCpy $INSTDIR "$LegacyInstallDir"
      SetOutPath "$INSTDIR"
    ${EndIf}
  ${EndIf}
!macroend

!macro RenameLegacyShortcut FOLDER
  !insertmacro IsShortcutTarget "${FOLDER}\AirMesh.lnk" "$INSTDIR\airmesh.exe"
  Pop $ShortcutTargetMatches
  ${If} $ShortcutTargetMatches = 1
    ${If} ${FileExists} "${FOLDER}\Airpeer.lnk"
      Delete "${FOLDER}\AirMesh.lnk"
    ${Else}
      Rename "${FOLDER}\AirMesh.lnk" "${FOLDER}\Airpeer.lnk"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $LegacyInstallDir != ""
  ${AndIf} $INSTDIR == $LegacyInstallDir
    !insertmacro RenameLegacyShortcut "$SMPROGRAMS"
    !insertmacro RenameLegacyShortcut "$DESKTOP"
    DeleteRegKey SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\AirMesh"
    DeleteRegKey SHCTX "Software\airmesh\AirMesh"
  ${EndIf}
!macroend
