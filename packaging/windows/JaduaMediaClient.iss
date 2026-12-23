#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{B1E26F7D-00CE-4C5F-8A62-24B75EFC726D}
AppName=Jadua Media Client
AppVersion={#AppVersion}
AppPublisher=Jadua Media
DefaultDirName={localappdata}\JaduaMedia
DefaultGroupName=Jadua Media Client
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
UninstallDisplayIcon={app}\JaduaMediaClient.exe
SetupIconFile=..\..\assets\icon.ico
OutputDir=..\..\dist
OutputBaseFilename=JaduaMediaClient-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "..\..\dist\win_pkg\*"; DestDir: "{app}"; Excludes: ".libmpv-version"; Flags: ignoreversion
Source: "..\..\dist\win_pkg\.libmpv-version"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Jadua Media Client"; Filename: "{app}\JaduaMediaClient.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Jadua Media Client"; Filename: "{app}\JaduaMediaClient.exe"; WorkingDir: "{app}"
Name: "{autoprograms}\Uninstall Jadua Media Client"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\JaduaMediaClient.exe"; Description: "Launch Jadua Media Client"; Flags: postinstall nowait skipifsilent
