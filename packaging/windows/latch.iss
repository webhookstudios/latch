; The Windows installer. Build with: ISCC /DVersion=x.y.z packaging\windows\latch.iss
; after the build workflow has filled dist\Latch (latch.exe, latch-relay.exe, licenses\).

[Setup]
AppId={{4C8B6E19-3A27-4D5F-9E12-8F0A5B7C2D41}
AppName=Latch
AppVersion={#Version}
AppPublisher=webhookstudios
AppPublisherURL=https://webhookstudioapps.netlify.app
DefaultDirName={autopf}\Latch
DefaultGroupName=Latch
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=Latch-{#Version}-windows-setup
SetupIconFile=..\icons\latch.ico
UninstallDisplayIcon={app}\latch.exe
LicenseFile=..\..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\..\dist\Latch\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Latch"; Filename: "{app}\latch.exe"
Name: "{autodesktop}\Latch"; Filename: "{app}\latch.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\Applications\latch.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Latch"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\latch.exe\shell\open\command"; ValueType: string; ValueData: """{app}\latch.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\latch.exe\SupportedTypes"; ValueType: string; ValueName: ".toml"; ValueData: ""
