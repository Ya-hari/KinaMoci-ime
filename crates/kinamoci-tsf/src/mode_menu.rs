//! 入力モードのアイコンを右クリックしたときのメニューと、そこから開くもの。
//!
//! メニューは、打っているアプリの中で出す。AppContainer のアプリと、昇格したアプリでは、
//! ほかのプログラムを開く項目を、選べないようにする(開けないか、管理者の権限で開いてしまうため)。

use std::path::{Path, PathBuf};

use kinamoci_core::session::Mode;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_BYCOMMAND, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::{PCWSTR, w};

use crate::launcher;
use crate::log::log;
use crate::registration;
use crate::stop;

/// メニューで選ぶもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Hiragana,
    Direct,
    Voice,
    Usage,
    Settings,
    Recovery,
    About,
}

/// 並び順(`None` は区切り線)。
const ITEMS: [Option<(Command, &str)>; 9] = [
    Some((Command::Hiragana, "ひらがな")),
    Some((Command::Direct, "英数")),
    // 設定で、音声入力がオンのときだけ出す
    Some((Command::Voice, "音声入力を始める")),
    None,
    Some((Command::Usage, "使い方")),
    Some((Command::Settings, "設定を開く")),
    Some((Command::Recovery, "KinaMoci の復旧")),
    None,
    Some((Command::About, "KinaMoci について")),
];

/// メニューの項目の番号(0 は、「何も選ばなかった」)。
fn id(command: Command) -> usize {
    command as usize + 1
}

fn from_id(wanted: usize) -> Option<Command> {
    ITEMS
        .iter()
        .flatten()
        .map(|(command, _)| *command)
        .find(|command| id(*command) == wanted)
}

/// `command` で開くものと、その引数。何も開かないものは `None`。`dll` は、この DLL のパス。
fn target(command: Command, dll: &Path) -> Option<(PathBuf, Option<&'static str>)> {
    let version_dir = dll.parent()?;
    let settings = || version_dir.join("kinamoci-settings.exe");
    match command {
        Command::Hiragana | Command::Direct | Command::Voice => None,
        Command::Usage => Some((settings(), Some("--page usage"))),
        Command::Settings => Some((settings(), None)),
        Command::About => Some((settings(), Some("--page about"))),
        // DLL は `KinaMoci\<版>\`、復旧は `KinaMoci\recovery\`
        Command::Recovery => Some((
            version_dir.parent()?.join("recovery").join("recover.cmd"),
            None,
        )),
    }
}

/// 選べるか。開くものがある項目は、このアプリから開いてよくて、ファイルがあるときだけ。
fn available(command: Command, dll: Option<&Path>, may_open: bool) -> bool {
    if matches!(
        command,
        Command::Hiragana | Command::Direct | Command::Voice
    ) {
        return true;
    }
    may_open
        && dll
            .and_then(|dll| target(command, dll))
            .is_some_and(|(file, _)| file.is_file())
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dll() -> Option<PathBuf> {
    registration::dll_path().ok().map(PathBuf::from)
}

/// `voice` は、音声入力をしているか(`None` なら、設定がオフなので、項目を出さない)。
fn fill(menu: HMENU, mode: Mode, voice: Option<bool>) -> windows::core::Result<()> {
    let dll = dll();
    let may_open = !stop::is_app_container() && !launcher::is_elevated();
    for item in ITEMS {
        let Some((command, label)) = item else {
            // SAFETY: `menu` は、作ったばかりの有効なメニュー
            unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) }?;
            continue;
        };
        let label = match (command, voice) {
            (Command::Voice, None) => continue,
            (Command::Voice, Some(true)) => "音声入力を終わる",
            _ => label,
        };
        let mut flags = MF_STRING | MF_BYCOMMAND;
        if !available(command, dll.as_deref(), may_open) {
            flags |= MF_GRAYED;
        }
        let current = match mode {
            Mode::Hiragana => Command::Hiragana,
            Mode::Direct => Command::Direct,
        };
        if command == current {
            flags |= MF_CHECKED;
        }
        let label = wide_z(label);
        // SAFETY: `menu` は有効。`label` は 0 で終わる文字列(メニューは、写しを持つ)
        unsafe { AppendMenuW(menu, flags, id(command), PCWSTR(label.as_ptr())) }?;
    }
    Ok(())
}

/// `at`(画面の座標)にメニューを出して、選ばれるまで待つ。選ばれなければ `None`。
///
/// **この中で、メッセージが処理される(アプリから呼び戻される)ので、何も借りたまま呼ばない。**
pub fn show(at: POINT, mode: Mode, voice: Option<bool>) -> Option<Command> {
    // メニューの持ち主には、このスレッドの窓が要る
    // SAFETY: このスレッドの、フォーカスのある窓(なければアクティブな窓)を読むだけ
    let owner = unsafe {
        let focus = GetFocus();
        if focus.is_invalid() {
            GetActiveWindow()
        } else {
            focus
        }
    };
    if owner.is_invalid() {
        log!("mode menu: no window to own the menu");
        return None;
    }
    // SAFETY: 空のメニューを作る(下で消す)
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    let chosen = match fill(menu, mode, voice) {
        Ok(()) => {
            // SAFETY: `menu` と `owner` は有効。`TPM_RETURNCMD` なので、戻り値は選んだ番号
            let chosen = unsafe {
                TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                    at.x,
                    at.y,
                    None,
                    owner,
                    None,
                )
            };
            chosen.0 as usize
        }
        Err(e) => {
            log!("mode menu: {e}");
            0
        }
    };
    // SAFETY: 上で作ったメニュー
    let _ = unsafe { DestroyMenu(menu) };
    from_id(chosen)
}

/// `command` のプログラムを開く(待たない)。
pub fn open(command: Command) {
    let dll = dll();
    let may_open = !stop::is_app_container() && !launcher::is_elevated();
    if !available(command, dll.as_deref(), may_open) {
        return;
    }
    let Some((file, arguments)) = dll.and_then(|dll| target(command, &dll)) else {
        return;
    };
    let path = wide_z(&file.to_string_lossy());
    let directory = file
        .parent()
        .map(|d| wide_z(&d.to_string_lossy()))
        .unwrap_or_else(|| vec![0]);
    let arguments = arguments.map(wide_z);
    // SAFETY: どの文字列も 0 で終わり、呼び出しの間、有効
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path.as_ptr()),
            arguments
                .as_ref()
                .map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
            PCWSTR(directory.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    // `ShellExecuteW` は、成功すると 32 より大きい値を返す
    if result.0 as usize <= 32 {
        log!("mode menu: cannot open {command:?}: {}", result.0 as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DLL: &str = r"C:\Program Files\KinaMoci\abc\kinamoci_tsf.dll";

    #[test]
    fn every_item_has_its_own_number() {
        let commands: Vec<Command> = ITEMS.iter().flatten().map(|(c, _)| *c).collect();
        assert_eq!(commands.len(), 7);
        for command in commands {
            assert_eq!(from_id(id(command)), Some(command));
        }
        assert_eq!(from_id(0), None);
    }

    #[test]
    fn settings_are_next_to_the_dll_and_recovery_is_one_folder_up() {
        let dll = Path::new(DLL);
        let settings = PathBuf::from(r"C:\Program Files\KinaMoci\abc\kinamoci-settings.exe");
        assert_eq!(
            target(Command::Usage, dll),
            Some((settings.clone(), Some("--page usage")))
        );
        assert_eq!(target(Command::Settings, dll), Some((settings, None)));
        assert_eq!(
            target(Command::Recovery, dll),
            Some((
                PathBuf::from(r"C:\Program Files\KinaMoci\recovery\recover.cmd"),
                None
            ))
        );
        assert_eq!(target(Command::Hiragana, dll), None);
    }

    #[test]
    fn modes_can_always_be_chosen_but_programs_only_where_they_may_be_opened() {
        // 実在するファイルを DLL の代わりにして、隣のファイルがないときと、開けないアプリのときを確かめる
        let dll = Path::new(DLL);
        assert!(available(Command::Direct, None, false));
        assert!(!available(Command::Settings, Some(dll), false));
        assert!(!available(
            Command::Settings,
            Some(Path::new(r"C:\no\such\kinamoci_tsf.dll")),
            true
        ));
    }
}
