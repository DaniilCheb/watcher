; Windows installer for Watcher. Built by CI: iscc /DVersion=x.y.z /DSource=<folder with watcher.exe> watcher.iss
#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Source
  #define Source "..\..\..\target\release"
#endif

[Setup]
AppId={{6F3C2B1E-8D4A-4E7B-9C21-5A0D7E3F9B42}
AppName=Watcher
AppVersion={#Version}
AppPublisher=Watcher
AppPublisherURL=https://github.com/samarthdesigns/watcher
DefaultDirName={localappdata}\Programs\Watcher
DefaultGroupName=Watcher
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\..\..\target\windows
OutputBaseFilename=Watcher-Setup-{#Version}-x64
SetupIconFile=..\..\icons\icon.ico
UninstallDisplayIcon={app}\watcher.exe
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: "startup"; Description: "Start Watcher when I sign in"; Flags: checkedonce

[Files]
Source: "{#Source}\watcher.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Watcher"; Filename: "{app}\watcher.exe"; Parameters: "--open"
Name: "{userstartup}\Watcher"; Filename: "{app}\watcher.exe"; Tasks: startup

[Run]
Filename: "{app}\watcher.exe"; Parameters: "--open"; Description: "Open Watcher"; Flags: nowait postinstall skipifsilent
