; DeskKeep Inno Setup 6 Installer Script
; Mirrors AgVerse's proven modern Inno Setup 6 configuration with automated
; Windows dependency checks and optional winget installs.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#ifndef BinaryPath
  #define BinaryPath "..\target\release\deskkeep.exe"
#endif

#define MyAppName "DeskKeep"
#define MyAppPublisher "Ayush"
#define MyAppURL "https://github.com/ayush1920/DeskKeep"
#define MyAppExeName "deskkeep.exe"

[Setup]
AppId={{8C4A9D21-7E3B-4F6A-9B12-D5E0F1A2C3B4}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={autopf}\{#MyAppName}
UninstallDisplayIcon={app}\{#MyAppExeName}
OutputDir=Output
OutputBaseFilename=DeskKeep-Setup-v{#MyAppVersion}-x64
SetupIconFile=..\assets\deskkeep.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DisableProgramGroupPage=yes
ArchitecturesInstallIn64BitMode=x64compatible
ArchitecturesAllowed=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "install_openssh"; Description: "Enable Windows OpenSSH Client if missing (required for remote control)"; GroupDescription: "Dependencies:"; Check: NeedsOpenSSH
Name: "install_deskflow"; Description: "Install Deskflow via winget (optional KVM mouse/keyboard sharing)"; GroupDescription: "Optional Dependencies:"; Flags: unchecked; Check: NeedsDeskflow
Name: "install_moonlight"; Description: "Install Moonlight via winget (optional low-latency video streaming)"; GroupDescription: "Optional Dependencies:"; Flags: unchecked; Check: NeedsMoonlight

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\deskkeep.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\deskkeep.svg"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\config.example.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\deskkeep.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\deskkeep.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MyAppExeName}"; ValueType: string; ValueData: "{app}\{#MyAppExeName}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MyAppExeName}"; ValueName: "Path"; ValueType: string; ValueData: "{app}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Applications\{#MyAppExeName}\DefaultIcon"; ValueType: string; ValueData: "{app}\deskkeep.ico,0"; Flags: uninsdeletekey

[Run]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command ""Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0"""; StatusMsg: "Enabling Windows OpenSSH Client..."; Flags: runhidden waituntilterminated skipifsilent; Tasks: install_openssh
Filename: "winget.exe"; Parameters: "install --id deskflow.deskflow -e --accept-package-agreements --accept-source-agreements"; StatusMsg: "Installing Deskflow (KVM)..."; Flags: waituntilterminated skipifsilent; Tasks: install_deskflow; Check: HasWinget
Filename: "winget.exe"; Parameters: "install --id MoonlightGameStreamingProject.Moonlight -e --accept-package-agreements --accept-source-agreements"; StatusMsg: "Installing Moonlight (streaming client)..."; Flags: waituntilterminated skipifsilent; Tasks: install_moonlight; Check: HasWinget
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent shellexec

[Code]
function FileExistsInPath(const FileName: String): Boolean;
begin
  Result := FileSearch(FileName, GetEnv('PATH')) <> '';
end;

function NeedsOpenSSH: Boolean;
begin
  Result := not FileExists(ExpandConstant('{sys}\OpenSSH\ssh.exe')) and not FileExistsInPath('ssh.exe');
end;

function NeedsDeskflow: Boolean;
begin
  Result := not FileExists(ExpandConstant('{commonpf}\Deskflow\deskflow-core.exe'))
        and not FileExists(ExpandConstant('{commonpf32}\Deskflow\deskflow-core.exe'));
end;

function NeedsMoonlight: Boolean;
begin
  Result := not FileExists(ExpandConstant('{commonpf}\Moonlight Game Streaming\Moonlight.exe'))
        and not FileExists(ExpandConstant('{localappdata}\Programs\Moonlight\Moonlight.exe'));
end;

function HasWinget: Boolean;
begin
  Result := FileExistsInPath('winget.exe')
         or FileExists(ExpandConstant('{localappdata}\Microsoft\WindowsApps\winget.exe'));
end;
