; Copy the release build to ..\release\ before compiling this script.
[Setup]
AppId=CleanScroll-0.27
AppName=Clean Scroll 0.27
AppVersion=0.27.0
AppVerName=Clean Scroll 0.27.0
VersionInfoVersion=0.27.0.0
VersionInfoProductVersion=0.27.0.0
DefaultDirName={localappdata}\Programs\Clean Scroll 0.27
DefaultGroupName=Clean Scroll 0.27
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\Installer
OutputBaseFilename=Clean-Scroll-0.27-Setup
SetupIconFile=..\clean-scroll.ico
UninstallDisplayIcon={app}\Clean Scroll.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
AppMutex=Local\CleanScroll-0.1-SingleInstance
SetupMutex=Local\CleanScroll-Setup
UsePreviousAppDir=no
AllowRootDirectory=no
AllowNetworkDrive=no
AllowUNCPath=no

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\release\Clean Scroll.exe"; DestDir: "{app}"; Flags: onlyifdoesntexist
Source: "..\README.md"; DestDir: "{app}"; Flags: onlyifdoesntexist
Source: "..\LICENSE"; DestDir: "{app}"; Flags: onlyifdoesntexist
Source: "..\CHANGELOG.md"; DestDir: "{app}"; Flags: onlyifdoesntexist

[Icons]
Name: "{autoprograms}\Clean Scroll 0.27"; Filename: "{app}\Clean Scroll.exe"
Name: "{autodesktop}\Clean Scroll 0.27"; Filename: "{app}\Clean Scroll.exe"; Tasks: desktopicon

[Code]
const
  CurrentUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\CleanScroll-0.27_is1';
  LegacyUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\CleanScroll-0.26_is1';

function CurrentVersionRegistered: Boolean;
begin
  Result := RegKeyExists(HKCU32, CurrentUninstallKey) or
    RegKeyExists(HKLM32, CurrentUninstallKey);
  if IsWin64 then
    Result := Result or RegKeyExists(HKCU64, CurrentUninstallKey) or
      RegKeyExists(HKLM64, CurrentUninstallKey);
end;

function SameDirectory(const A, B: String): Boolean;
begin
  Result := CompareText(RemoveBackslashUnlessRoot(ExpandFileName(A)),
    RemoveBackslashUnlessRoot(ExpandFileName(B))) = 0;
end;

function RegisteredLegacyDirectory(Root: Integer; const Target: String): Boolean;
var
  Existing: String;
begin
  Result := False;
  if RegQueryStringValue(Root, LegacyUninstallKey, 'InstallLocation', Existing) then
    if Existing <> '' then
      Result := SameDirectory(Target, Existing);
end;

function ReservedLegacyDirectory(const Target: String): Boolean;
begin
  Result := SameDirectory(Target, ExpandConstant('{localappdata}\Programs\Clean Scroll 0.26')) or
    RegisteredLegacyDirectory(HKCU32, Target) or RegisteredLegacyDirectory(HKLM32, Target);
  if IsWin64 then
    Result := Result or RegisteredLegacyDirectory(HKCU64, Target) or
      RegisteredLegacyDirectory(HKLM64, Target);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Target: String;
begin
  Target := ExpandConstant('{app}');
  if CheckForMutexes('Local\CleanScroll-0.1-SingleInstance') then
    Result := 'Exit all running Clean Scroll versions before installing.'
  else if CurrentVersionRegistered then
    Result := 'Clean Scroll 0.27 is already registered. Uninstall that version first; settings are retained.'
  else if ReservedLegacyDirectory(Target) then
    Result := 'The selected path belongs to the older version. Choose a different new folder.'
  else if DirExists(Target) or FileExists(Target) then
    Result := 'The selected path already exists. Choose a new folder so existing files cannot be overwritten.'
  else
    Result := '';
  if Result <> '' then Log('Clean Scroll setup refused: ' + Result);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Exe: String;
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    Exe := ExpandConstant('{app}\Clean Scroll.exe');
    ResultCode := -1;
    { Delegate the exact REG_SZ ownership check to the installed executable.
      No blanket registry deletion, no forced process termination. }
    if not FileExists(Exe) then
      Log('Autostart cleanup unavailable: installed executable missing.')
    else if not Exec(Exe, '--remove-own-autostart', ExpandConstant('{app}'),
      SW_HIDE, ewWaitUntilTerminated, ResultCode) then
      Log('Could not launch autostart cleanup.')
    else if ResultCode = 0 then
    begin
      Log('Autostart cleanup completed; absent and foreign entries preserved.');
      Exit;
    end
    else
      Log('Autostart cleanup failed: exit code ' + IntToStr(ResultCode));
    SuppressibleMsgBox('Could not verify or remove this installation''s autostart entry. Uninstall will continue. Check the CleanScroll startup entry manually if necessary.',
      mbError, MB_OK, IDOK);
  end;
end;
