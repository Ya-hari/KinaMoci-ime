; KinaMoci のインストールのウィザード(Inno Setup 6.7.4)。
;
; このウィザードは殻。中身の確認・昇格・コピー・登録・巻き戻しは、scripts\windows\install.ps1 が行う。
; ここでは、zip と同じ中身を一時フォルダに展開して、install.ps1 を呼び、終了コードを画面に出すだけ。
;   0 = 登録して、サーバーも動いた / 1 = 失敗(元に戻した)/ 2 = 登録したが、サーバーは動いていない
;
; 昇格しない(PrivilegesRequired=lowest)。install.ps1 は、昇格する前の、使っている本人のプロセスで確認をして、
; 必要なところだけ昇格し直すため。ウィザード自身は、何も入れない(アンインストーラーも作らない)。
; 「アプリと機能」の項目とスタートメニューは、install.ps1 が作る。解除は、インストール先の uninstall.ps1 が行う。
;
; 使い方: ISCC /DAppVersion=0.1.0 /DPackageDir=<package.ps1 が作ったフォルダ> /O<出力先> packaging\kinamoci.iss
#ifndef AppVersion
  #error AppVersion を指定してください
#endif
#ifndef PackageDir
  #error PackageDir を指定してください
#endif

[Setup]
AppName=KinaMoci
AppVersion={#AppVersion}
AppPublisher=ya-hari
AppPublisherURL=https://github.com/Ya-hari/KinaMoci-ime
AppCopyright=Copyright (c) ya-hari
; setup.exe のプロパティの「詳細」。実行ファイル(build-support\version_info.rs)と同じ内容にする
VersionInfoProductName=KinaMoci
VersionInfoDescription=KinaMoci セットアップ
VersionInfoCopyright=Copyright (c) ya-hari
VersionInfoVersion={#AppVersion}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductVersion={#AppVersion}
VersionInfoProductTextVersion={#AppVersion}
OutputBaseFilename=KinaMoci-{#AppVersion}-setup
PrivilegesRequired=lowest
CreateAppDir=no
Uninstallable=no
; 64 ビット版の PowerShell を使うために、64 ビットのモードで動かす。ARM64 の Windows は対象外
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
DisableWelcomePage=no
; 同意の画面は、本体(MIT OR Apache-2.0)の全文。LICENSE-MIT・LICENSE-APACHE とそろっていることは test-wizard.ps1 が確かめる
LicenseFile=wizard-license.txt
InfoBeforeFile=wizard-info.txt
SetupIconFile=..\assets\brand\kinamoci.ico
WizardStyle=modern
; 絵は assets\brand から。左の大きい絵は make-wizard-images.ps1 で作る。画面の拡大率に合うものが選ばれる
WizardImageFile=images\wizard-large-202.png,images\wizard-large-252.png,images\wizard-large-303.png,images\wizard-large-404.png
WizardSmallImageFile=..\assets\brand\icons\kinamoci-64.png,..\assets\brand\icons\kinamoci-128.png,..\assets\brand\icons\kinamoci-256.png
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
Source: "{#PackageDir}\*"; DestDir: "{tmp}\pkg"; Flags: dontcopy recursesubdirs

[Run]
; 完了画面の「使い方を開く」。入れた DLL と同じフォルダの設定画面を開く(静かなインストールでは、開かない)
Filename: "{code:SettingsExe}"; Parameters: "--page usage"; Description: "使い方を開く"; Flags: postinstall nowait skipifsilent; Check: CanOpenUsage

[Code]
var
  InstallCode: Integer;

{ 登録されている DLL と同じフォルダの、設定画面。分からなければ空。キーは scripts\windows\common.ps1 と同じ }
function SettingsExe(Param: String): String;
var
  Dll: String;
begin
  Result := '';
  if RegQueryStringValue(HKLM64, 'SOFTWARE\Classes\CLSID\{2CAD496E-FA02-4ADF-997C-75CF3CB88486}\InprocServer32', '', Dll) then
    Result := ExtractFilePath(Dll) + 'kinamoci-settings.exe';
end;

function CanOpenUsage(): Boolean;
begin
  Result := ((InstallCode = 0) or (InstallCode = 2)) and FileExists(SettingsExe(''));
end;

function InitializeSetup(): Boolean;
begin
  Result := True;
  { 管理者として起動すると、install.ps1 の事前の確認が、使っている本人ではなく管理者の設定を見ることがある }
  if IsAdmin() then
    Result := SuppressibleMsgBox(
      '管理者として起動されています。ふつうは、ダブルクリックでそのまま起動してください(必要なときに、昇格を求めます)。' + #13#10#13#10 +
      'このまま続けますか?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDYES) = IDYES;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Package, Params: String;
begin
  Result := '';
  ExtractTemporaryFiles('{tmp}\pkg\*');
  Package := ExpandConstant('{tmp}\pkg');
  Params := '-NoProfile -ExecutionPolicy Bypass -File ' + AddQuotes(Package + '\scripts\windows\install.ps1') +
    ' -Dll ' + AddQuotes(Package + '\bin\kinamoci_tsf.dll') +
    ' -Server ' + AddQuotes(Package + '\bin\kinamoci-server.exe') +
    ' -Ctl ' + AddQuotes(Package + '\bin\kinamoci-ctl.exe') +
    ' -DataDir ' + AddQuotes(Package + '\data');
  { 作業フォルダは system32 にする(起動したサーバーが、一時フォルダを開いたままにしないように) }
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params, ExpandConstant('{sys}'),
    SW_SHOWNORMAL, ewWaitUntilTerminated, InstallCode) then
    Result := 'PowerShell を起動できませんでした: ' + SysErrorMessage(InstallCode)
  else if (InstallCode <> 0) and (InstallCode <> 2) then
    Result := 'インストールできませんでした(終了コード ' + IntToStr(InstallCode) + ')。変更は元に戻しています。' +
      '理由は、PowerShell の画面に出た内容を見てください。';
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID <> wpFinished then
    exit;
  if InstallCode = 2 then
    WizardForm.FinishedLabel.Caption :=
      'KinaMoci を登録しましたが、サーバーが動いていません。ひらがなは打てますが、変換できません。' + #13#10#13#10 +
      'ログ: %LOCALAPPDATA%\KinaMoci\log\server.log'
  else
    WizardForm.FinishedLabel.Caption :=
      'KinaMoci を登録しました。Win+Space で「日本語 - KinaMoci」を選んで使います。' + #13#10#13#10 +
      '既定の入力方式は、変えていません。解除は「設定 > アプリ > インストールされているアプリ」からできます。';
  { ラベルの高さは、元の文に合わせてある。直さないと、長い文は下が切れる }
  WizardForm.FinishedLabel.AdjustHeight;
  { 文が伸びた分、「使い方を開く」のチェックを下げる(重ならないように) }
  WizardForm.RunList.Top := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height + ScaleY(12);
end;
