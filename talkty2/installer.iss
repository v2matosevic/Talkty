#define VersionFile FileOpen(SourcePath + "\..\version.txt")
#define TalktyVersion Trim(FileRead(VersionFile))
#expr FileClose(VersionFile)
#define ProjectUrl "https://github.com/v2matosevic/Talkty"
; The Rust product has its own identity and data directory. Setup never
; removes an earlier WPF installation or copies credentials from it.
[Setup]
AppId={{40B3B244-F2E7-4F8E-83EA-C01DEEE60345}
AppName=Talkty
AppVersion={#TalktyVersion}
AppVerName=Talkty {#TalktyVersion}
VersionInfoVersion={#TalktyVersion}.0
AppPublisher=Version2
AppPublisherURL={#ProjectUrl}
AppSupportURL={#ProjectUrl}/issues
AppUpdatesURL={#ProjectUrl}/releases/latest
AppMutex=Local\Version2.Talkty.Desktop.2
DefaultDirName={localappdata}\Programs\Talkty2
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=no
RestartApplications=no
UsePreviousTasks=no
SetupIconFile=..\Talkty.App\Resources\tray.ico
UninstallDisplayIcon={app}\Talkty.exe
OutputDir=dist
OutputBaseFilename=TalktySetup-{#TalktyVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Start Talkty in the &tray when I sign in"; Flags: unchecked
[Files]
Source: "dist\Talkty2\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
[Icons]
Name: "{userprograms}\Talkty"; Filename: "{app}\Talkty.exe"; Parameters: "--show"; WorkingDir: "{app}"
Name: "{userdesktop}\Talkty"; Filename: "{app}\Talkty.exe"; Parameters: "--show"; WorkingDir: "{app}"; Tasks: desktopicon
[Run]
Filename: "{app}\Talkty.exe"; Parameters: "--show"; Description: "Open Talkty"; Flags: postinstall nowait skipifsilent
[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Talkty2"; ValueData: """{app}\Talkty.exe"" --startup"; Tasks: startup
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Talkty2"; Flags: dontcreatekey uninsdeletevalue
[Code]
function InitializeSetup(): Boolean;
var
  Code: Integer;
begin
  Result := FileExists(ExpandConstant('{sys}\vcruntime140.dll')) and
            FileExists(ExpandConstant('{sys}\vcruntime140_1.dll')) and
            FileExists(ExpandConstant('{sys}\msvcp140.dll')) and
            FileExists(ExpandConstant('{sys}\vcomp140.dll'));
  if not Result then
  begin
    Log('Microsoft Visual C++ x64 runtime is missing.');
    if SuppressibleMsgBox('Talkty needs the Microsoft Visual C++ x64 runtime.' + #13#10 +
      'Download it from Microsoft, install it, then run Talkty Setup again.' + #13#10#13#10 +
      'Open the Microsoft download now?', mbConfirmation, MB_YESNO, IDNO) = IDYES then
      ShellExec('open', 'https://aka.ms/vc14/vc_redist.x64.exe', '', '', SW_SHOWNORMAL, ewNoWait, Code);
  end;
end;
