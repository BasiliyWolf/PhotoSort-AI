#define AppName "PhotoSort AI"
#define AppVersion "1.0.0"
[Setup]
AppId={{B23F2F44-BFE8-4C89-A579-0BC5B8E8F62B}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=PhotoSort AI
DefaultDirName={localappdata}\Programs\PhotoSort AI
DefaultGroupName=PhotoSort AI
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=PhotoSort-AI-1.0.0-setup-x64
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\PhotoSortAI.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
[Files]
Source: "..\dist\PhotoSort-AI-1.0.0-portable\PhotoSortAI.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\PhotoSort-AI-1.0.0-portable\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\PhotoSort-AI-1.0.0-portable\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\PhotoSort-AI-1.0.0-portable\THIRD_PARTY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\PhotoSort-AI-1.0.0-portable\download-models.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\PhotoSort-AI-1.0.0-portable\import-geonames.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\PhotoSort-AI-1.0.0-portable\onnxruntime-notices\*"; DestDir: "{app}\onnxruntime-notices"; Flags: ignoreversion recursesubdirs createallsubdirs
[Icons]
Name: "{group}\PhotoSort AI"; Filename: "{app}\PhotoSortAI.exe"
Name: "{autodesktop}\PhotoSort AI"; Filename: "{app}\PhotoSortAI.exe"; Tasks: desktopicon
[Run]
Filename: "{app}\PhotoSortAI.exe"; Description: "{cm:LaunchProgram,PhotoSort AI}"; Flags: nowait postinstall skipifsilent
; Never remove user catalog, models, settings or photo folders on uninstall.
