; Supra LAN Sync 1.0.1 — Inno Setup script (unsigned installer)
; Build: ISCC.exe installer\supra-lan-sync.iss
; Expects SupraLANSync.exe in ..\dist\app\ (copied by release workflow / scripts\package.ps1)

#define MyAppName "Supra LAN Sync"
#define MyAppVersion "1.0.1"
#define MyAppPublisher "Supra LAN Sync"
#define MyAppExeName "SupraLANSync.exe"
#define MyAppId "{{7E1E6F4B-5C0D-4D0B-9A6E-5F1C2B7A9D10}"

[Setup]
AppId={#MyAppId}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription={#MyAppName} Setup
DefaultDirName={autopf}\Supra LAN Sync
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=SupraLANSync_Setup_{#MyAppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName={#MyAppName} {#MyAppVersion}
UninstallDisplayIcon={app}\{#MyAppExeName}
SetupLogging=yes
CloseApplications=yes
RestartApplications=no
; No automatic update download; app checks public GitHub Releases manually.
; The installer is UNSIGNED (no code signing certificate) — Windows SmartScreen may warn.

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: checkedonce
Name: "startmenu"; Description: "Create Start Menu shortcuts"; GroupDescription: "Shortcuts:"; Flags: checkedonce
Name: "autostart"; Description: "Start Supra LAN Sync when I sign in (per-user, current account)"; GroupDescription: "Startup:"; Flags: unchecked
Name: "firewall"; Description: "Open Windows Firewall for Supra LAN Sync (TCP 47812 / UDP 47811 on private local subnet)"; GroupDescription: "Network:"; Flags: checkedonce

[Files]
Source: "..\dist\app\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\app\README.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\dist\app\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\dist\app\docs\*"; DestDir: "{app}\docs"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "..\dist\app\LICENSE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: startmenu
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"; Tasks: startmenu
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon
Name: "{userstartup}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: autostart

[Run]
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Supra LAN Sync"""; Flags: runhidden waituntilterminated; Tasks: firewall; StatusMsg: "Configuring Windows Firewall..."
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Supra LAN Sync TCP"""; Flags: runhidden waituntilterminated; Tasks: firewall; StatusMsg: "Configuring Windows Firewall..."
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Supra LAN Sync UDP"""; Flags: runhidden waituntilterminated; Tasks: firewall; StatusMsg: "Configuring Windows Firewall..."
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""Supra LAN Sync TCP"" dir=in action=allow program=""{app}\{#MyAppExeName}"" protocol=TCP localport=47812 enable=yes profile=private remoteip=localsubnet"; Flags: runhidden waituntilterminated; Tasks: firewall
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""Supra LAN Sync UDP"" dir=in action=allow program=""{app}\{#MyAppExeName}"" protocol=UDP localport=47811 enable=yes profile=private remoteip=localsubnet"; Flags: runhidden waituntilterminated; Tasks: firewall
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Stop the running application before removing binaries (State lives in %LOCALAPPDATA%, not removed).
Filename: "{sys}\taskkill.exe"; Parameters: "/IM {#MyAppExeName} /F"; Flags: runhidden waituntilterminated; RunOnceId: "StopApp"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Supra LAN Sync"""; Flags: runhidden waituntilterminated; RunOnceId: "FwDel1"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Supra LAN Sync TCP"""; Flags: runhidden waituntilterminated; RunOnceId: "FwDel2"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Supra LAN Sync UDP"""; Flags: runhidden waituntilterminated; RunOnceId: "FwDel3"

[UninstallDelete]
; Only installer-owned leftovers in the install directory. NEVER touch synced user folders.
; User config/state/backups/logs live under %LOCALAPPDATA%\SupraLANSync and are intentionally preserved.
Type: filesandordirs; Name: "{app}\docs"
Type: dirifempty; Name: "{app}"

[Code]
function InitializeSetup(): Boolean;
var
  I: Integer;
begin
  Result := True;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  // On upgrade/install: nothing destructive. Existing %LOCALAPPDATA%\SupraLANSync
  // (config, group membership, SQLite index, backups, logs) is left untouched by design.
end;
