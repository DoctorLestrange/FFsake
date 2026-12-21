#ifndef AppVersion
  #define AppVersion "0.4.2"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\release-artifacts"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "FFsake-v" + AppVersion + "-windows-x64-setup"
#endif

[Setup]
AppId={{7E8C3B9D-4F2A-4D7A-9C3E-81B4A2F0E201}
AppName=FFsake
AppVersion={#AppVersion}
AppVerName=FFsake {#AppVersion}
AppPublisher=DoctorLestrange
AppPublisherURL=https://github.com/DoctorLestrange/FFsake
AppSupportURL=https://github.com/DoctorLestrange/FFsake/issues
AppUpdatesURL=https://github.com/DoctorLestrange/FFsake/releases
DefaultDirName={autopf}\FFsake
DefaultGroupName=FFsake
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile=..\..\assets\ffsake.ico
UninstallDisplayIcon={app}\FFsake.exe
UninstallDisplayName=FFsake
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut for FFsake"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "runnerdesktopicon"; Description: "Create a desktop shortcut for FFsake &Runner"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\ffsake.exe"; DestDir: "{app}"; DestName: "FFsake.exe"; Flags: ignoreversion
Source: "..\..\target\release\ffsake-runner.exe"; DestDir: "{app}"; DestName: "ffsake-runner.exe"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\FFsake"; Filename: "{app}\FFsake.exe"; Comment: "FFsake - FFmpeg Command Studio"
Name: "{group}\FFsake Runner"; Filename: "{app}\ffsake-runner.exe"; Comment: "FFsake Runner - Standalone FFmpeg Batch Executor"
Name: "{group}\Uninstall FFsake"; Filename: "{uninstallexe}"
Name: "{autodesktop}\FFsake"; Filename: "{app}\FFsake.exe"; Tasks: desktopicon; Comment: "FFsake - FFmpeg Command Studio"
Name: "{autodesktop}\FFsake Runner"; Filename: "{app}\ffsake-runner.exe"; Tasks: runnerdesktopicon; Comment: "FFsake Runner - Standalone FFmpeg Batch Executor"

[Run]
Filename: "{app}\FFsake.exe"; Description: "{cm:LaunchProgram,FFsake}"; Flags: nowait postinstall skipifsilent
