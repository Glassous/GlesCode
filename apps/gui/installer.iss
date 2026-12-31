[Setup]
SourceDir=..\..
AppId=GlesCode.Preview
AppName=GlesCode
SetupIconFile=apps\gui\icon.ico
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
Name: desktopicon; Description: "创建桌面快捷方式"; Flags: unchecked
[Icons]
Name: "{autodesktop}\GlesCode"; Filename: "{app}\GlesCode.exe"; Tasks: desktopicon

[Messages]
SetupAppTitle=安装程序
SetupWindowTitle=安装 %1
UninstallAppTitle=卸载
UninstallAppFullTitle=卸载 %1
ButtonBack=< 上一步(&B)
ButtonNext=下一步(&N) >
ButtonInstall=安装(&I)
ButtonOK=确定
ButtonCancel=取消
ButtonYes=是(&Y)
ButtonNo=否(&N)
ButtonFinish=完成(&F)
ButtonBrowse=浏览(&B)...
ButtonWizardBrowse=浏览(&R)...
ButtonNewFolder=新建文件夹
ExitSetupTitle=退出安装
ExitSetupMessage=安装尚未完成。确定要退出吗？
WelcomeLabel1=欢迎安装 [name]
WelcomeLabel2=即将在本机安装 [name/ver]。
ClickNext=点击“下一步”继续，或点击“取消”退出。
BrowseDialogTitle=选择文件夹
BrowseDialogLabel=请选择文件夹，然后点击“确定”。
WizardSelectDir=选择安装位置
SelectDirDesc=将 [name] 安装到哪里？
SelectDirLabel3=[name] 将安装到以下文件夹。
SelectDirBrowseLabel=点击“下一步”继续，或点击“浏览”选择其他文件夹。
DiskSpaceGBLabel=至少需要 [gb] GB 可用空间。
DiskSpaceMBLabel=至少需要 [mb] MB 可用空间。
WizardSelectTasks=其他选项
SelectTasksDesc=选择安装选项
SelectTasksLabel2=请选择安装 [name] 时要执行的操作，然后点击“下一步”。
WizardReady=准备安装
ReadyLabel1=即将在本机安装 [name]。
ReadyLabel2a=点击“安装”开始，或点击“上一步”修改选项。
ReadyLabel2b=点击“安装”开始。
ReadyMemoDir=安装位置：
ReadyMemoTasks=其他选项：
WizardPreparing=正在准备安装
PreparingDesc=正在准备安装 [name]。
WizardInstalling=正在安装
InstallingLabel=正在安装 [name]，请稍候。
StatusExtractFiles=正在解压文件...
FinishedHeadingLabel=[name] 安装完成
FinishedLabelNoIcons=[name] 已安装。
FinishedLabel=[name] 已安装，可从开始菜单启动。
ClickFinish=点击“完成”退出安装程序。
ConfirmUninstall=确定要卸载 %1 和所有组件吗？
WizardUninstalling=正在卸载
UninstallStatusLabel=正在卸载 %1，请稍候。
UninstalledAll=已卸载 %1。
