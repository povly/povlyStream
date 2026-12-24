; Установщик povly-stream (Inno Setup 6). Файл в UTF-8 с BOM — без BOM
; ISCC читает русские строки как ANSI и портит их.
; Локально: ISCC /DAppVersion=0.3.0 packaging\windows\installer.iss
; В CI: .github/workflows/release.yml (Package (installer)).
; Staging — povly-stream-windows-amd64/ в корне репозитория (после cargo build).

#ifndef AppVersion
#define AppVersion "0.0.0"
#endif

#ifndef StagingDir
#define StagingDir "povly-stream-windows-amd64"
#endif

#ifndef OutBase
#define OutBase "povly-stream-windows-amd64-setup"
#endif

[Setup]
SourceDir=..\..
AppId={{197973A4-60A2-4221-A88D-636D2FAD3D22}}
AppName=PovlyStream
AppVersion={#AppVersion}
AppPublisher=Anatoly Porshnyov
DefaultDirName={localappdata}\Programs\povly-stream
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=windows
OutputBaseFilename={#OutBase}
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
SetupIconFile=assets\icon\povly-stream.ico
UninstallDisplayIcon={app}\povly-stream.exe
; GPL-3.0: страница лицензии при установке (SourceDir = корень репо).
LicenseFile=LICENSE

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; Flags: unchecked

[Files]
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\povly-stream.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\themes\*.json"; DestDir: "{app}\themes"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\PovlyStream"; Filename: "{app}\povly-stream.exe"
Name: "{autodesktop}\PovlyStream"; Filename: "{app}\povly-stream.exe"; Tasks: desktopicon

[Run]
; Без skipifsilent: тихое обновление (/VERYSILENT из in-app апдейтера)
; само перезапускает приложение с новой версией (запрос 2026-12-21).
Filename: "{app}\povly-stream.exe"; Description: "Запустить povly-stream"; Flags: nowait postinstall
