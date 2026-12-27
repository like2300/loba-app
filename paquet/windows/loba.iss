; Installateur Windows de Loba, fait avec Inno Setup 6.
; Lancez construire.ps1 : il prépare les fichiers.

[Setup]
; Ne jamais changer cet identifiant : il relie une nouvelle version à l'ancienne.
AppId={{6F0B7C1E-5B0C-4E0B-9C57-2C6D3B0A9E41}
AppName=Loba
AppVersion={#Version}
AppVerName=Loba {#Version}
AppPublisher=Loba
AppPublisherURL=https://like2300.github.io/loba-app/
VersionInfoVersion={#Version}
; Pour l'utilisateur seul : Windows ne demande pas de mot de passe administrateur.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Loba
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.18362
LicenseFile=..\..\target\licences\loba-LICENSE.txt
SetupIconFile=loba.ico
UninstallDisplayIcon={app}\loba.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
SourceDir=.
OutputDir=..\..
OutputBaseFilename=loba_{#Version}_windows
CloseApplications=yes
RestartApplications=no
ChangesAssociations=yes

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "bureau"; Description: "Créer un raccourci sur le bureau"

[Files]
Source: "..\..\target\release\loba.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\ffmpeg\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\ffmpeg\ffprobe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\licences\*.txt"; DestDir: "{app}\licences"; Flags: ignoreversion
Source: "..\licences\*.txt"; Excludes: "rust-crates-LICENSES.txt"; DestDir: "{app}\licences"; Flags: ignoreversion
Source: "..\..\android\licences\*.txt"; DestDir: "{app}\licences"; Flags: ignoreversion
Source: "licences\*.txt"; DestDir: "{app}\licences"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Loba"; Filename: "{app}\loba.exe"
Name: "{autodesktop}\Loba"; Filename: "{app}\loba.exe"; Tasks: bureau

[Registry]
; Loba apparaît dans « Ouvrir avec » pour les vidéos, sans devenir le lecteur par défaut.
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Loba"
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe\shell\open\command"; ValueType: string; ValueData: """{app}\loba.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe\SupportedTypes"; ValueType: string; ValueName: ".mkv"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe\SupportedTypes"; ValueType: string; ValueName: ".mp4"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe\SupportedTypes"; ValueType: string; ValueName: ".avi"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\loba.exe\SupportedTypes"; ValueType: string; ValueName: ".webm"; ValueData: ""

[Run]
Filename: "{app}\loba.exe"; Description: "Ouvrir Loba"; Flags: nowait postinstall skipifsilent
; Mise à jour lancée par Loba : la nouvelle version s'ouvre seule.
Filename: "{app}\loba.exe"; Flags: nowait; Check: Relancer

[Code]
function Relancer: Boolean;
begin
  Result := ExpandConstant('{param:RELANCER|0}') = '1';
end;
