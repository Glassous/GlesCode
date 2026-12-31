[Setup]
SourceDir=..\..
AppId=GlesCode.Preview
AppName=GlesCode
AppVersion=0.1.0
DefaultDirName={localappdata}\Programs\GlesCode
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=release
OutputBaseFilename=GlesCode-0.1.0-win-x64
Compression=lzma2/fast
SolidCompression=yes
UninstallDisplayIcon={app}\GlesCode.exe
WizardStyle=modern
[Files]
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "notices\*"; DestDir: "{app}\notices"; Flags: ignoreversion
Source: "dist\GlesCode.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "dist\runtime\*"; DestDir: "{app}\runtime"; Flags: ignoreversion recursesubdirs createallsubdirs
[Icons]
Name: "{autoprograms}\GlesCode"; Filename: "{app}\GlesCode.exe"
[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked
[Icons]
Name: "{autodesktop}\GlesCode"; Filename: "{app}\GlesCode.exe"; Tasks: desktopicon
