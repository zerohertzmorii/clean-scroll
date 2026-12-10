; Copy the release build to ..\release\ before compiling this script.
[Setup]
AppId=CleanScroll-0.26
AppName=Clean Scroll 0.26
AppVersion=0.26.0
DefaultDirName={localappdata}\Programs\Clean Scroll 0.26
DefaultGroupName=Clean Scroll 0.26
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\Installer
OutputBaseFilename=Clean-Scroll-0.26-Setup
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

[Icons]
Name: "{autoprograms}\Clean Scroll 0.26"; Filename: "{app}\Clean Scroll.exe"
Name: "{autodesktop}\Clean Scroll 0.26"; Filename: "{app}\Clean Scroll.exe"; Tasks: desktopicon

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if CheckForMutexes('Local\CleanScroll-0.1-SingleInstance') then
    Result := 'Exit all running Clean Scroll versions before installing.'
  else if DirExists(ExpandConstant('{app}')) or FileExists(ExpandConstant('{app}')) then
    Result := 'The selected path already exists. Choose a new folder so existing files cannot be overwritten.'
  else
    Result := '';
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
