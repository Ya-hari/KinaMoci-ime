#!/usr/bin/env bash
# KinaMoci の Linux 版(配布物の install.sh で入れたもの)を解除するスクリプト。
# 既定では、設定・ユーザー辞書・学習のデータは残す。消すときは --remove-user-data を付ける。
#
# 使い方:
#   ./uninstall.sh [--prefix DIR] [--remove-user-data]
#
#   --prefix DIR         入れた場所(既定: このスクリプトが DIR/share/kinamoci/ にあればその DIR、なければ ~/.local)
#   --remove-user-data   学習・記録・ユーザー辞書も消す(settings.json は残す)

set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
# 入れた場所の share/kinamoci/uninstall.sh から動かしたときは、その場所を既定にする
if [[ "$(basename "${HERE}")" == "kinamoci" && "$(basename "$(dirname "${HERE}")")" == "share" ]]; then
    PREFIX="$(dirname "$(dirname "${HERE}")")"
else
    PREFIX="${HOME}/.local"
fi
REMOVE_USER_DATA=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix)
            if [[ $# -lt 2 || -z "$2" ]]; then
                echo "--prefix には、入れた場所を付けてください" >&2
                exit 2
            fi
            PREFIX="$2"
            shift 2
            ;;
        --remove-user-data)
            REMOVE_USER_DATA=1
            shift
            ;;
        -h|--help)
            sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "不明なオプションです: $1" >&2
            exit 2
            ;;
    esac
done

case "${PREFIX}" in
    /*) ;;
    *) PREFIX="$(pwd)/${PREFIX}" ;;
esac
PREFIX="${PREFIX%/}"
if [[ -z "${PREFIX}" || "${PREFIX}" == "/usr" ]]; then
    echo "${PREFIX:-/} は、このスクリプトでは扱いません(ディストリのパッケージの場所のため)" >&2
    exit 2
fi

if [[ ! -e "${PREFIX}/bin/kinamoci-server" && ! -e "${PREFIX}/lib/fcitx5/kinamoci.so" && ! -d "${PREFIX}/share/kinamoci" ]]; then
    echo "${PREFIX} には、KinaMoci が見つかりません。--prefix で、入れた場所を指定してください" >&2
    exit 1
fi

if [[ "${EUID}" -eq 0 ]]; then
    SERVICE_FILE="/etc/systemd/user/kinamoci-server.service"
else
    SERVICE_FILE="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user/kinamoci-server.service"
fi

user_systemd_available() {
    [[ "${EUID}" -ne 0 ]] &&
        command -v systemctl >/dev/null 2>&1 &&
        systemctl --user show-environment >/dev/null 2>&1
}

echo "サーバーを止めます..."
if user_systemd_available; then
    systemctl --user disable --now kinamoci-server.service >/dev/null 2>&1 || true
fi
if [[ -x "${PREFIX}/bin/kinamoci-ctl" ]]; then
    "${PREFIX}/bin/kinamoci-ctl" stop >/dev/null 2>&1 || true
fi

echo "ファイルを消します: ${PREFIX}"
rm -f "${SERVICE_FILE}"
if user_systemd_available; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
fi

rm -f "${PREFIX}/bin/kinamoci-server" "${PREFIX}/bin/kinamoci-ctl"
rm -f "${PREFIX}/lib/fcitx5/kinamoci.so"
rm -f "${PREFIX}/share/fcitx5/addon/kinamoci.conf"
rm -f "${PREFIX}/share/fcitx5/inputmethod/kinamoci.conf"
for theme in kinamoci kinamoci-dark; do
    rm -f "${PREFIX}/share/fcitx5/themes/${theme}/theme.conf"
    rmdir "${PREFIX}/share/fcitx5/themes/${theme}" 2>/dev/null || true
done
rm -rf "${PREFIX}/share/kinamoci/data"
rm -f "${PREFIX}/share/kinamoci/uninstall.sh"
rmdir "${PREFIX}/share/kinamoci" 2>/dev/null || true
rm -rf "${PREFIX}/share/licenses/kinamoci"

if [[ "${REMOVE_USER_DATA}" -eq 1 ]]; then
    rm -rf "${XDG_DATA_HOME:-${HOME}/.local/share}/kinamoci"
    rm -rf "${XDG_STATE_HOME:-${HOME}/.local/state}/kinamoci"
    rm -f "${XDG_CONFIG_HOME:-${HOME}/.config}/kinamoci/user-dictionary.tsv"
    echo "学習・記録・ユーザー辞書も消しました(settings.json は残しています)。"
else
    echo "設定・ユーザー辞書・学習のデータは残しています。"
fi

echo ""
echo "解除しました。"
echo "  - fcitx5 を使っているときは、fcitx5 -r で起動し直してください"
echo "  - 入れるときに足した環境変数(~/.config/environment.d/kinamoci.conf や ~/.profile の FCITX_ADDON_DIRS など)は、手で消してください"
