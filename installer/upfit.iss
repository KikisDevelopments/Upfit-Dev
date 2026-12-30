; Upfit installer (Inno Setup 7). Built by tools/release/package.py, which passes:
;   Stage    folder with the files to install          Out       output folder
;   Release  0.1.0-beta.2.1                            Display   Beta 2.1
;   Numeric  0.1.0.21                                  HaveCheck 1 when the app knows --check
;   Sign     1 when a sign tool named "upfit" is given on the command line
;
; For the current user only, no administrator rights. Silent:
;   upfit-<version>-setup.exe /VERYSILENT [/DIR="C:\folder"] [/TASKS="desktopicon,openwith"]
;   unins000.exe /VERYSILENT [/REMOVESETTINGS=1]
; Started by Upfit after "Update now": /UPFITUPDATE="<folder of this update>", see [Code] and
; crates/upfit-update/src/hand_over.rs, which is the other half.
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
; The installed Upfit holds this while it runs. An installation by hand asks the user to close it, so that no unsaved
; work is lost. An update waits for it in InitializeSetup, before Setup looks.
AppMutex=UpfitIsRunning-6B0E3A53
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
Filename: "{app}\upfit.exe"; Parameters: "--after-update"; WorkingDir: "{app}"; Flags: nowait; Check: IsUpdate

[Code]
// ---- An update that Upfit has started. Upfit is still open then: it closes when it sees "ready".
const
  AppRuns = 'UpfitIsRunning-6B0E3A53';
  UpdateRuns = 'UpfitIsUpdating-6B0E3A53';
  Entry = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B0E3A53-2F0B-4C57-9E3C-0D6C0B1B7A21}_is1';

var
  UpdateDir: String;    // empty: an installation by hand
  OldApp: String;       // the program folder that is replaced
  UpfitEnded: Boolean;  // from here on somebody has to start it again
  Copied: Boolean;      // the old programs are in UpdateDir\previous
  Installed: Boolean;

function IsUpdate(): Boolean;
begin
  Result := UpdateDir <> '';
end;

procedure Report(Word: String);
begin
  Log('update: ' + Word);
  SaveStringToFile(UpdateDir + '\result', Word, False);
end;

function InitializeSetup(): Boolean;
var
  I: Integer;
begin
  Result := True;
  UpdateDir := RemoveBackslashUnlessRoot(ExpandConstant('{param:UPFITUPDATE|}'));
  if UpdateDir = '' then
    Exit;
  Result := False;
  if not DirExists(UpdateDir) or not RegQueryStringValue(HKCU, Entry, 'InstallLocation', OldApp) then begin
    UpdateDir := '';
    Exit;
  end;
  // a start of Upfit by the user ends at once while this is there
  CreateMutex(UpdateRuns);
  if not SaveStringToFile(UpdateDir + '\ready', 'ready', False) then
    Exit;
  for I := 1 to 600 do begin
    if FileExists(UpdateDir + '\go') or FileExists(UpdateDir + '\stop') then
      Break;
    Sleep(100);
  end;
  if FileExists(UpdateDir + '\stop') or not FileExists(UpdateDir + '\go') then
    Exit;
  for I := 1 to 600 do begin
    if not CheckForMutexes(AppRuns) then begin
      UpfitEnded := True;
      Result := True;
      Exit;
    end;
    Sleep(100);
  end;
  Report('busy');
end;

// The mutex goes a moment before Windows lets go of the program file.
function IsFree(Name: String): Boolean;
var
  F: TFileStream;
  I: Integer;
begin
  Result := not FileExists(Name);
  for I := 1 to 300 do begin
    if Result then
      Exit;
    try
      F := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
      F.Free;
      Result := True;
    except
      Sleep(100);
    end;
  end;
end;

// Setup does not bring back a file it has replaced, so a copy of the old programs is kept. A text that is returned ends
// Setup before anything was changed.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Names: array[0..1] of String;
  I: Integer;
begin
  Result := '';
  if not IsUpdate() then
    Exit;
  OldApp := AddBackslash(OldApp);
  Names[0] := 'upfit.exe';
  Names[1] := 'upfit-cli.exe';
  if not ForceDirectories(UpdateDir + '\previous') then
    Result := 'The folder for the old programs could not be made.';
  for I := 0 to 1 do
    if (Result = '') and FileExists(OldApp + Names[I]) then begin
      if not IsFree(OldApp + Names[I]) then
        Result := Names[I] + ' is still in use.'
      else if not CopyFile(OldApp + Names[I], UpdateDir + '\previous\' + Names[I], False) then
        Result := Names[I] + ' could not be copied.';
    end;
  Copied := Result = '';
  if Result <> '' then
    Log('update: ' + Result);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Installed := True;
end;

procedure DeinitializeSetup();
var
  Code: Integer;
begin
  if not IsUpdate() or not UpfitEnded then
    Exit;
  if Installed then begin
    Report('ok');
    Exit;
  end;
  OldApp := AddBackslash(OldApp);
  if Copied then begin
    CopyFile(UpdateDir + '\previous\upfit.exe', OldApp + 'upfit.exe', False);
    CopyFile(UpdateDir + '\previous\upfit-cli.exe', OldApp + 'upfit-cli.exe', False);
  end;
  Report('failed');
  Exec(OldApp + 'upfit.exe', '--after-update', OldApp, SW_SHOWNORMAL, ewNoWait, Code);
end;

// ---- Removing Upfit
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
  // what an update left: the installer, a copy of the old programs, a log. Only folders that Upfit made
  DelTree(Dir + '\updates\try-*', False, True, True);
  RemoveDir(Dir + '\updates');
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
  DelTree(Dir + '\updates', True, True, True);
  DelTree(Dir + '\addons', True, True, True);
  RemoveDir(Dir);
end;
