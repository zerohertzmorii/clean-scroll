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
  if DirExists(ExpandConstant('{app}')) then
    Result := 'The selected folder already exists. Choose a new folder so existing files cannot be overwritten.'
  else
    Result := '';
end;
