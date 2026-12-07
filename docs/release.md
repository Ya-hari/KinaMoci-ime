# リリースの作り方

## 流れ

1. `main` にマージすると、[release-please](https://github.com/googleapis/release-please) がリリースの PR を作る(または更新する)。版と `CHANGELOG.md` は、Conventional Commits の題から決まる
2. その PR をマージすると、タグとリリース(0.x は pre-release)ができる
3. 同じワークフロー([release.yml](../.github/workflows/release.yml))が、Windows でビルドして、zip・`SHA256SUMS.txt`・ビルドの証明を付ける

3 が失敗したら、GitHub の画面で「Re-run failed jobs」を押す。

版は、`Cargo.toml` の `workspace.package.version` と、`Cargo.lock` の KinaMoci の crate を、release-please が書き換える。

## 最初に必要な、リポジトリの設定

- 「Settings > Actions > General」の「Allow GitHub Actions to create and approve pull requests」を有効にする
- 任意: シークレット `RELEASE_PLEASE_TOKEN`(このリポジトリの Contents と Pull requests に書き込める fine-grained トークン)。ないと、リリースの PR では CI が動かない

## 試す

「Actions > Release > Run workflow」で実行すると、zip を作って、実行の画面に残すだけ(リリースには何もしない)。

手元では、次のとおり(何も登録しない)。手元で作った実行ファイルには、手元のフォルダの名前が入るので、配らない。

```powershell
cargo build --release -p kinamoci-tsf -p kinamoci-server -p kinamoci-settings -p kinamoci-dictool
# 辞書を build\ に作る(README の「辞書を作る」)
cargo about generate --workspace --locked --fail -o THIRD-PARTY-LICENSES.html packaging/about.hbs   # cargo install cargo-about --version 0.9.3 --locked --features cli
packaging\package.ps1 -Version 0.1.0 -ThirdPartyLicenses THIRD-PARTY-LICENSES.html          # dist\ にできる
```

## ウィザード(Inno Setup 6.7.4)

[packaging/kinamoci.iss](../packaging/kinamoci.iss) は、zip と同じ中身を一時フォルダに展開して `install.ps1` を呼ぶだけの殻。`install.ps1` の呼び方と終了コードの扱いは、[packaging/test-wizard.ps1](../packaging/test-wizard.ps1) が、偽の中身で確かめる(CI でも動く)。

**`setup.exe` は、まだリリースに付けない。** 「アプリと機能」から消せるようにする(`install.ps1`・`uninstall.ps1` の変更)のが先。
