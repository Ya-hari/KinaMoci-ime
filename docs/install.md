# KinaMoci の入れ方(配布版)

**開発中のソフトです。** 登録や解除の失敗で、日本語が入力できなくなるおそれがあります。先に、戻し方(`docs\recovery.md`)を読んでください。

## 必要なもの

- x64 の Windows(ARM64 は対象外)
- 日本語の言語リストに Microsoft IME があること(なければ、何も変更せずに止まります)
- 管理者の権限(登録のときに、確認が出ます)

## 1. 取得して、確かめる

[リリースのページ](https://github.com/Ya-hari/KinaMoci-ime/releases)から、`KinaMoci-<版>-windows-x64.zip` と `SHA256SUMS.txt` を取得します。0.x は pre-release です。

```powershell
Get-FileHash .\KinaMoci-<版>-windows-x64.zip -Algorithm SHA256   # SHA256SUMS.txt の値と同じことを確かめる
```

GitHub CLI があれば、このリポジトリのワークフローで作られたものかも確かめられます。

```powershell
gh attestation verify .\KinaMoci-<版>-windows-x64.zip --repo Ya-hari/KinaMoci-ime
```

## 2. 展開する

展開の前に、zip を右クリックして「プロパティ」を開き、「許可する」(ブロックの解除)にチェックがあれば入れます。それから「すべて展開」します。

## 3. 登録する

展開したフォルダの `install.cmd` をダブルクリックします。管理者の確認のあと、結果が表示されます。

登録しても、既定の入力方式は変わりません。**Win+Space** で「日本語 - KinaMoci」に切り替えます。

## 署名について

実行ファイルと DLL には、署名がありません。

- SmartScreen が「Windows によって PC が保護されました」と出すことがあります。1 の確認をしたうえで、「詳細情報」から実行できます
- Smart App Control が有効な PC では、署名のないファイルは止められます。**そのために Smart App Control を無効にすることは、おすすめしません。** この版は、そういう PC では使えません
- ウイルス対策ソフトが警告することがあります

## 設定

`bin\kinamoci-settings.exe` を実行します。いまは、展開したフォルダから起動します。

## 状態の確認・更新・解除

| すること | 実行するもの |
|---|---|
| 状態を調べる | `status.cmd` |
| 新しい版にする | 新しい zip を展開して、`install.cmd` |
| 解除する | `uninstall.cmd`(登録、サーバーの自動起動、`%ProgramFiles%\KinaMoci` にコピーしたものを消す) |

解除しても、`%LOCALAPPDATA%\KinaMoci`(設定・学習・ログ)は残ります。不要なら、手で消してください。

展開したフォルダは、解除に使うので、残しておいてください。

## 入力できなくなったら

`docs\recovery.md` の順に試してください。`scripts\windows\recover.cmd` をダブルクリックすると、状態を表示します(表示だけでは、何も変更しません)。

## ライセンス

KinaMoci は MIT OR Apache-2.0、設定画面は GPL バージョン 3 です。辞書は元データごとのライセンスです。全文は `licenses` フォルダ、ソースコードの場所は `SOURCE.txt` にあります。
