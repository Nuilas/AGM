#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif

#define MyAppName "Antigravity Manager"
#define MyAppShortName "Antigravity Manager"
#define MyAppPublisher "Nuilas"
#define MyAppURL "https://github.com/Nuilas/AGM"
#define MyAppExeName "aio-desktop.exe"
#define MyCliExeName "aio.exe"
#define VcRedistUrl "https://aka.ms/vs/17/release/vc_redist.x64.exe"
#define VcRedistDocsUrl "https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist"
#define AntigravityUrl "https://antigravity.google"

[Setup]
AppId={{B48C17F1-5A93-4D6D-9B78-4A56D53B10E2}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\Programs\{#MyAppShortName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Antigravity-Manager-Setup-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
CloseApplications=force
RestartApplications=yes
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Masaüstünde kısayol oluştur"; GroupDescription: "Ek görevler:"; Flags: unchecked
Name: "autostart"; Description: "Windows başlangıcında otomatik çalıştır"; GroupDescription: "Ek görevler:"
Name: "addpath"; Description: "CLI komutunu (aio) kullanıcı PATH ortam değişkenine ekle"; GroupDescription: "Ek görevler:"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion restartreplace
Source: "..\target\release\{#MyCliExeName}"; DestDir: "{app}"; Flags: ignoreversion restartreplace

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "AntigravityManager"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{#MyAppName} uygulamasını şimdi başlat"; Flags: nowait postinstall skipifsilent

[Code]
var
  DownloadPage: TDownloadWizardPage;
  NeedVcRedist: Boolean;
  InstallVcRedist: Boolean;
  VcRedistInstallerPath: String;
  AntigravityMissing: Boolean;

function IsVcRedistInstalled(): Boolean;
var
  Installed: Cardinal;
begin
  Result :=
    (RegQueryDWordValue(HKLM64, 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64', 'Installed', Installed) and (Installed = 1)) or
    (RegQueryDWordValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\x64', 'Installed', Installed) and (Installed = 1)) or
    FileExists(ExpandConstant('{sys}\vcruntime140.dll'));
end;

function PathContainsExecutable(const FileName: String): Boolean;
var
  PathEnv, Dir, Candidate: String;
  P: Integer;
begin
  Result := False;
  PathEnv := GetEnv('PATH');
  while PathEnv <> '' do
  begin
    P := Pos(';', PathEnv);
    if P > 0 then
    begin
      Dir := Trim(Copy(PathEnv, 1, P - 1));
      Delete(PathEnv, 1, P);
    end
    else
    begin
      Dir := Trim(PathEnv);
      PathEnv := '';
    end;
    if Dir <> '' then
    begin
      Candidate := AddBackslash(Dir) + FileName;
      if FileExists(Candidate) then
      begin
        Result := True;
        Exit;
      end;
    end;
  end;
end;

function IsAntigravityInstalled(): Boolean;
begin
  Result :=
    DirExists(ExpandConstant('{localappdata}\Programs\Antigravity')) or
    DirExists(ExpandConstant('{localappdata}\Antigravity')) or
    DirExists(ExpandConstant('{autopf}\Antigravity')) or
    PathContainsExecutable('agy.exe') or
    PathContainsExecutable('agy.cmd') or
    PathContainsExecutable('antigravity.exe');
end;

procedure OpenExternalUrl(const Url: String);
var
  ErrorCode: Integer;
begin
  ShellExec('open', Url, '', '', SW_SHOWNORMAL, ewNoWait, ErrorCode);
end;

procedure InitializeWizard();
begin
  DownloadPage := CreateDownloadPage(
    'Gereksinimler İndiriliyor',
    'Eksik sistem bileşenleri resmi Microsoft sunucusundan indiriliyor...',
    nil
  );
  NeedVcRedist := not IsVcRedistInstalled();
  InstallVcRedist := False;
  AntigravityMissing := not IsAntigravityInstalled();
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Choice: Integer;
begin
  Result := True;
  if CurPageID = wpReady then
  begin
    if NeedVcRedist and (not WizardSilent()) then
    begin
      Choice := MsgBox(
        'Microsoft Visual C++ 2015-2022 Redistributable (x64) sistemde bulunamadı.' + #13#10 + #13#10 +
        'Kurulum sırasında otomatik olarak indirilip kurulsun mu?' + #13#10 +
        '(Hayır derseniz resmi indirme sayfası açılır.)',
        mbConfirmation,
        MB_YESNO
      );
      if Choice = IDYES then
      begin
        InstallVcRedist := True;
        VcRedistInstallerPath := ExpandConstant('{tmp}\vc_redist.x64.exe');
        DownloadPage.Clear;
        DownloadPage.Add('{#VcRedistUrl}', 'vc_redist.x64.exe', '');
        DownloadPage.Show;
        try
          try
            DownloadPage.Download;
          except
            if DownloadPage.AbortedByUser then
              Result := False
            else
            begin
              MsgBox(
                'Visual C++ Redistributable indirilemedi. Resmi indirme sayfası açılacak.',
                mbError,
                MB_OK
              );
              InstallVcRedist := False;
              OpenExternalUrl('{#VcRedistDocsUrl}');
            end;
          end;
        finally
          DownloadPage.Hide;
        end;
      end
      else
      begin
        InstallVcRedist := False;
        OpenExternalUrl('{#VcRedistDocsUrl}');
      end;
    end;
  end;
end;

procedure AddToUserPath(const DirToAdd: String);
var
  CurrentPath, NormalizedDir, CheckPath: String;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', CurrentPath) then
    CurrentPath := '';
  NormalizedDir := RemoveBackslashUnlessRoot(DirToAdd);
  CheckPath := ';' + Uppercase(CurrentPath) + ';';
  if Pos(';' + Uppercase(NormalizedDir) + ';', CheckPath) = 0 then
  begin
    if (CurrentPath <> '') and (CurrentPath[Length(CurrentPath)] <> ';') then
      CurrentPath := CurrentPath + ';';
    CurrentPath := CurrentPath + NormalizedDir;
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', CurrentPath);
  end;
end;

procedure RemoveFromUserPath(const DirToRemove: String);
var
  CurrentPath, Entry, NewPath, NormalizedTarget: String;
  P: Integer;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', CurrentPath) then
    Exit;
  NormalizedTarget := Uppercase(RemoveBackslashUnlessRoot(DirToRemove));
  NewPath := '';
  while CurrentPath <> '' do
  begin
    P := Pos(';', CurrentPath);
    if P > 0 then
    begin
      Entry := Trim(Copy(CurrentPath, 1, P - 1));
      Delete(CurrentPath, 1, P);
    end
    else
    begin
      Entry := Trim(CurrentPath);
      CurrentPath := '';
    end;
    if (Entry <> '') and (Uppercase(RemoveBackslashUnlessRoot(Entry)) <> NormalizedTarget) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Entry;
    end;
  end;
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ResultCode: Integer;
begin
  if CurStep = ssPostInstall then
  begin
    if WizardIsTaskSelected('addpath') then
      AddToUserPath(ExpandConstant('{app}'));

    if InstallVcRedist and FileExists(VcRedistInstallerPath) then
    begin
      if not Exec(VcRedistInstallerPath, '/install /passive /norestart', '', SW_SHOW, ewWaitUntilTerminated, ResultCode) then
      begin
        if not WizardSilent() then
        begin
          MsgBox(
            'Visual C++ Redistributable kurulumu başlatılamadı. Resmi indirme sayfası açılacak.',
            mbError,
            MB_OK
          );
          OpenExternalUrl('{#VcRedistDocsUrl}');
        end;
      end;
    end;

    if AntigravityMissing and (not WizardSilent()) then
    begin
      if MsgBox(
        'Antigravity (veya agy CLI) bu bilgisayarda algılanmadı.' + #13#10 +
        'Hesap geçişi ve kota sorgusu için Antigravity kurulu olmalıdır.' + #13#10 + #13#10 +
        'Resmi Antigravity indirme sayfasını şimdi açmak ister misiniz?',
        mbInformation,
        MB_YESNO
      ) = IDYES then
        OpenExternalUrl('{#AntigravityUrl}');
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromUserPath(ExpandConstant('{app}'));
end;
