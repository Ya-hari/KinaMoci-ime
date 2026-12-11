#!/usr/bin/env bash
# リリースの説明文に足す「この版に関わった人」の節を、標準出力に書く。GitHub には何も書き込まない。
#
# 使い方: scripts/release/contributors.sh <タグ> [前のタグ]
#   前のタグを省くと、<タグ> の 1 つ前の版(正式なリリース)。<タグ> がまだないときは、最新の版。
#
# 前のタグからそのタグまでにマージされた PR の作者を並べる。ボットは外す。初めての人は「はじめての方」に分ける。
# PR の一覧と「初めての人」は、GitHub の自動のリリースノート(generate-notes)から取る。
set -euo pipefail

tag=${1:?使い方: contributors.sh <タグ> [前のタグ]}
previous=${2:-}
if [ -z "$previous" ]; then
    releases=$(gh release list --exclude-pre-releases --exclude-drafts --limit 100 --json tagName --jq '.[].tagName')
    if grep -qxF "$tag" <<<"$releases"; then
        previous=$(awk -v t="$tag" 'found { print; exit } $0 == t { found = 1 }' <<<"$releases")
    else
        previous=$(head -n 1 <<<"$releases")
    fi
fi

args=(-f "tag_name=$tag")
[ -n "$previous" ] && args+=(-f "previous_tag_name=$previous")
# タグがまだないときは、main の先頭までを数える
gh api "repos/{owner}/{repo}/git/ref/tags/$tag" >/dev/null 2>&1 || args+=(-f target_commitish=main)
notes=$(gh api repos/{owner}/{repo}/releases/generate-notes "${args[@]}" --jq .body | tr -d '\r')

# 「* 題 by @作者 in …/pull/番号」の行の番号
numbers=$(sed -nE 's#^\* .* by @[^ ]+ in https://github\.com/[^ ]+/pull/([0-9]+)$#\1#p' <<<"$notes")
# 「* @作者 made their first contribution in …」の行の作者
first=$(sed -nE 's#^\* @([^ ]+) made their first contribution in .*#\1#p' <<<"$notes")

authors=''
for n in $numbers; do
    # ボットの PR(release-please、Dependabot など)は、何も出ない
    authors+=$(gh pr view "$n" --json author --jq '.author | select(.is_bot | not) | .login')$'\n'
done
authors=$(sed '/^$/d' <<<"$authors" | sort -fu)
[ -n "$authors" ] || exit 0

newcomers=$(grep -xF -f <(sed '/^$/d' <<<"$first") <<<"$authors" || true)
returning=$(grep -vxF -f <(sed '/^$/d' <<<"$first") <<<"$authors" || true)
mentions() { sed 's/^/@/' | paste -sd ' ' -; }

echo '## この版に関わった人'
if [ -n "$returning" ]; then
    echo
    mentions <<<"$returning"
fi
if [ -n "$newcomers" ]; then
    echo
    echo '### はじめての方'
    echo
    mentions <<<"$newcomers"
fi
