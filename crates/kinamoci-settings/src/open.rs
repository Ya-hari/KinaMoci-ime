//! 起動のときの指定(`--page`)と、ほかのものを開く操作。

use std::path::{Path, PathBuf};

/// `--page <名前>` で開けるページと、`ui/app.slint` の一覧の中の番号。
const PAGES: [(&str, i32); 2] = [("usage", 1), ("about", 7)];

/// 引数から、最初に開くページの番号を読む。指定がない・知らない名前なら `None`(いつものページ)。
pub fn page_from_args(mut args: impl Iterator<Item = String>) -> Option<i32> {
    args.find(|a| a == "--page")?;
    let name = args.next()?;
    PAGES
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, index)| *index)
}

/// 復旧のスクリプト。インストール先(`…\KinaMoci\<ハッシュ>\` の隣の `recovery\`)にあるときだけ。
pub fn recovery_script() -> Option<PathBuf> {
    recovery_next_to(&std::env::current_exe().ok()?).filter(|script| script.is_file())
}

fn recovery_next_to(exe: &Path) -> Option<PathBuf> {
    let root = exe.parent()?.parent()?;
    Some(root.join("recovery").join("recover.cmd"))
}

/// エクスプローラーでダブルクリックしたのと同じように開く(スクリプトは、新しいコンソールの窓で動く)。
/// 開けなくても、設定画面はそのまま使える。
pub fn run_like_a_double_click(path: &Path) {
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(args: &[&str]) -> Option<i32> {
        page_from_args(args.iter().map(ToString::to_string))
    }

    #[test]
    fn the_page_is_read_from_the_arguments() {
        assert_eq!(page(&["--page", "usage"]), Some(1));
        assert_eq!(page(&["--page", "about"]), Some(7));
        assert_eq!(page(&[]), None);
        assert_eq!(page(&["--page"]), None);
        assert_eq!(page(&["--page", "no-such"]), None);
        assert_eq!(page(&["usage"]), None);
    }

    #[test]
    fn the_page_numbers_match_the_list_in_the_window() {
        let ui = include_str!("../ui/app.slint");
        let line = ui
            .lines()
            .find(|l| l.contains("property <[string]> pages:"))
            .expect("ページの一覧");
        // 引用符で区切ると、奇数番目が名前
        let names: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        assert_eq!(names[1], "使い方");
        assert_eq!(names[7], "KinaMoci について");
        assert!(!names.contains(&"ショートカット"));
    }

    #[test]
    fn the_recovery_script_is_beside_the_version_folder() {
        let exe = Path::new("root")
            .join("abc123")
            .join("kinamoci-settings.exe");
        assert_eq!(
            recovery_next_to(&exe),
            Some(Path::new("root").join("recovery").join("recover.cmd"))
        );
    }
}
