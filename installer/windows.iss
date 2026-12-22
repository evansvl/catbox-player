; Installer for Windows, made with Inno Setup 6:
;   iscc /DVersion=0.1.0 installer\windows.iss
; Installs for the current user, so it needs no administrator.

#ifndef Version
  #error Pass the version: /DVersion=0.1.0
#endif

[Setup]
; Stays the same in all versions: updates find the installed one by it.
AppId={{6F0C2B1E-5B7D-4C39-9E0B-3E5B1B1F7A52}
AppName=Catbox Player
AppVersion={#Version}
AppPublisher=evansvl
AppPublisherURL=https://github.com/evansvl/catbox-player
DefaultDirName={localappdata}\Programs\Catbox Player
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile=..\LICENSE
SetupIconFile=..\crates\desktop\ui\icon.ico
UninstallDisplayIcon={app}\catbox-player-desktop.exe
OutputDir=..\target\installer
OutputBaseFilename=catbox-player-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; The player quits by itself before an update; this is for when it is open.
CloseApplications=force
RestartApplications=no

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\catbox-player-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Catbox Player"; Filename: "{app}\catbox-player-desktop.exe"
Name: "{autodesktop}\Catbox Player"; Filename: "{app}\catbox-player-desktop.exe"; Tasks: desktopicon

[Registry]
; Written by the player when "Start with the computer" is turned on.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Catbox Player"; ValueType: none; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\catbox-player-desktop.exe"; Description: "{cm:LaunchProgram,Catbox Player}"; Flags: nowait postinstall skipifsilent
; After an update the player comes back by itself.
Filename: "{app}\catbox-player-desktop.exe"; Flags: nowait; Check: IsUpdate

[Code]
function IsUpdate: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/UPDATE') = 0 then
      Result := True;
end;
