#define AppName "Throttle"
#define AppVersion GetEnv("THROTTLE_VERSION")
#define SourceDir GetEnv("THROTTLE_STAGE")

[Setup]
AppId={{0B9DE0B5-4491-41F5-BD53-5BBCA4B80034}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=FlowLimit
DefaultDirName={autopf}\Throttle
DefaultGroupName=Throttle
OutputDir={#SourceDir}\..
OutputBaseFilename=Throttle-Setup
SetupIconFile=assets\throttle.ico
UninstallDisplayIcon={app}\throttle.exe
ArchitecturesInstallIn64BitMode=x64
PrivilegesRequired=admin
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
Uninstallable=yes

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Throttle"; Filename: "{app}\throttle.exe"
Name: "{autoprograms}\Uninstall Throttle"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Throttle"; Filename: "{app}\throttle.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Run]
Filename: "{app}\throttle.exe"; Description: "Launch Throttle"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "schtasks.exe"; Parameters: "/Delete /TN Throttle /F"; Flags: runhidden; RunOnceId: "RemoveThrottleStartupTask"

