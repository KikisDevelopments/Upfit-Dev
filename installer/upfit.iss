; Upfit installer (Inno Setup 7). Built by tools/release/package.py, which passes:
;   Stage    folder with the files to install          Out       output folder
;   Release  0.1.0-beta.1.1                            Display   0.1.0 beta 1.1
;   Numeric  0.1.0.11                                  HaveCheck 1 when the app knows --check
;   Sign     1 when a sign tool named "upfit" is given on the command line
;
; For the current user only, no administrator rights. Silent:
;   upfit-<version>-setup.exe /VERYSILENT [/DIR="C:\folder"] [/TASKS="desktopicon,openwith"]
;   unins000.exe /VERYSILENT [/REMOVESETTINGS=1]
;
; SetupArchitecture=x64: a 32-bit Setup would extract and run a 64-bit helper that no sign tool reaches.
; With SignTool, Inno Setup signs Setup, the uninstaller and the copies Setup makes of itself while running.

#ifndef Release
  #error Build this with tools/release/package.py
#endif

[Setup]
AppId={{6B0E3A53-2F0B-4C57-9E3C-0D6C0B1B7A21}
AppName=Upfit
AppVersion={#Release}
AppVerName=Upfit {#Display}
AppPublisher=Upfit contributors
AppCopyright=Copyright (c) 2026 Upfit contributors
VersionInfoVersion={#Numeric}
VersionInfoProductTextVersion={#Release}
VersionInfoDescription=Upfit Setup
SetupArchitecture=x64
MinVersion=10.0
PrivilegesRequired=lowest
DefaultDirName={autopf}\Upfit
DefaultGroupName=Upfit
DisableProgramGroupPage=yes
SetupIconFile=..\apps\upfit-app\resources\upfit.ico
UninstallDisplayIcon={app}\upfit.exe
UninstallDisplayName=Upfit
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
TimeStampsInUTC=yes
ChangesAssociations=yes
OutputDir={#Out}
OutputBaseFilename=upfit-{#Release}-setup
#if Sign == "1"
SignTool=upfit
SignedUninstaller=yes
#endif

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "openwith"; Description: "Offer Upfit under ""Open with"" for .z3d and .yft files (your default program stays)"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\Upfit"; Filename: "{app}\upfit.exe"; WorkingDir: "{app}"
#if HaveCheck == "1"
Name: "{group}\Upfit Check"; Filename: "{app}\upfit.exe"; Parameters: "--check"; WorkingDir: "{app}"
#endif
Name: "{autodesktop}\Upfit"; Filename: "{app}\upfit.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
; Only "Open with" entries. The default program of a file type is never changed.
Root: HKA; Subkey: "Software\Classes\Upfit.Model"; ValueType: string; ValueData: "Vehicle model"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Upfit.Model\DefaultIcon"; ValueType: string; ValueData: "{app}\upfit.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Upfit.Model\shell\open\command"; ValueType: string; ValueData: """{app}\upfit.exe"" --open ""%1"""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.z3d\OpenWithProgids"; ValueType: string; ValueName: "Upfit.Model"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.yft\OpenWithProgids"; ValueType: string; ValueName: "Upfit.Model"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith

[Run]
Filename: "{app}\upfit.exe"; Description: "Start Upfit"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent

[Code]
// Settings stay unless the user says otherwise. Projects are never touched. Two folders stay in every case:
// "parked" (files Upfit moved out of the game folder) and "uv_layouts" (pictures the user exported).
function SettingsDir(): String;
begin
  Result := GetEnv('UPFIT_CONFIG_DIR');
  if Result = '' then
    Result := ExpandConstant('{localappdata}\upfit');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir: String;
  Remove: Boolean;
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  Dir := SettingsDir();
  if not DirExists(Dir) then
    Exit;
  if UninstallSilent() then
    Remove := ExpandConstant('{param:REMOVESETTINGS|0}') = '1'
  else
    Remove := MsgBox('Also remove your Upfit settings?' + #13#10#13#10 +
      'This removes saved workspaces, themes and the add-ons you installed. Your projects, and files Upfit moved out of the game folder, stay.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
  if not Remove then
    Exit;
  DelTree(Dir + '\*.json', False, True, False);
  DelTree(Dir + '\workspaces', True, True, True);
  DelTree(Dir + '\themes', True, True, True);
  DelTree(Dir + '\kit_scans', True, True, True);
  DelTree(Dir + '\addons', True, True, True);
  RemoveDir(Dir);
end;
