#!/usr/bin/env bash
# Cargo.toml・Cargo.lock・fcitx5 アドオン(frontends/fcitx5/CMakeLists.txt)の、KinaMoci の版を書き換える。先行版のビルドの中だけで使う(コミットしない)。
# 使い方: set-version.sh <版(0.6.0-alpha.1 など)>     リポジトリのルートで実行する
#
# 実行ファイルの版・設定画面の表示・更新の確かめは、どれも Cargo の版(CARGO_PKG_VERSION)を見る。
# fcitx5 アドオンがサーバーに伝える版は、CMakeLists.txt の、末尾に x-release-please-version の印がある行。
# 正式な版は、release-please が書き換える(release-please-config.json の extra-files)。
set -euo pipefail
version=${1:?使い方: set-version.sh <版>}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta)\.[0-9]+)?$ ]] || { echo "::error::版の形が違います: $version" >&2; exit 1; }

# Cargo.toml: 最初の version = "…"([workspace.package])
awk -v v="$version" '!done && /^version = "/ { sub(/"[^"]*"/, "\"" v "\""); done = 1 } { print } END { exit !done }' Cargo.toml > Cargo.toml.new
# Cargo.lock: kinamoci- で始まるクレートの version
awk -v v="$version" '
    /^\[\[package\]\]/ { ours = 0 }
    /^name = "kinamoci-/ { ours = 1 }
    ours && /^version = "/ { sub(/"[^"]*"/, "\"" v "\""); n++ }
    { print }
    END { exit !n }' Cargo.lock > Cargo.lock.new
# CMakeLists.txt: 印のある行の "…"(1 行だけのはず)
cmake=frontends/fcitx5/CMakeLists.txt
awk -v v="$version" '/# x-release-please-version\r?$/ { sub(/"[^"]*"/, "\"" v "\""); n++ } { print } END { exit n != 1 }' "$cmake" > "$cmake.new" \
    || { rm -f "$cmake.new" Cargo.toml.new Cargo.lock.new; echo "::error::$cmake に、版の行(印のある行)がちょうど 1 つありません" >&2; exit 1; }
mv Cargo.toml.new Cargo.toml
mv Cargo.lock.new Cargo.lock
mv "$cmake.new" "$cmake"
echo "版を $version にしました" >&2
