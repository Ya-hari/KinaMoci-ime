//! 音声入力を始めるキーを、押して決めるときの決まり(画面に依存しない)。

use kinamoci_ipc::settings::{KeyCombo, VoiceKey};

/// 押されたキー。`key` は GPUI の名前(`h`・`7`・`f5`・`space`・`escape` など)。
#[derive(Debug, Clone, Copy, Default)]
pub struct Pressed<'a> {
    pub key: &'a str,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Ctrl+Alt(AltGr)で文字を打つキーか(ドイツ語の配列の `@` など)
    pub types_text: bool,
}

/// 押されたキーで決める。使えなければ、そのわけ。
pub fn choose(p: Pressed) -> Result<VoiceKey, &'static str> {
    if p.win {
        return Err("Windows キーを使う組み合わせは、Windows が使うので選べません");
    }
    if p.ctrl && !p.alt && !p.shift {
        return match p.key {
            "space" => Ok(VoiceKey::CtrlSpace),
            "f7" => Err("Ctrl+F7 は、ユーザー辞書への登録に使っているので選べません"),
            _ => Err(
                "Ctrl だけの組み合わせは、コピーなどに使うので選べません。Shift か Alt も一緒に押してください",
            ),
        };
    }
    if !p.ctrl {
        return Err("Ctrl+Shift か Ctrl+Alt と一緒に押してください");
    }
    if p.alt && p.shift {
        return Err("Shift と Alt は、どちらか片方だけにしてください");
    }
    if p.alt && p.key == "delete" {
        return Err("Ctrl+Alt+Del は、Windows が使うので選べません");
    }
    if p.types_text {
        return Err("このキーボードでは文字を打つ組み合わせなので、選べません");
    }
    KeyCombo::new(p.alt, p.key)
        .map(VoiceKey::Combo)
        .ok_or("文字・数字・F1〜F12 のどれかと組み合わせてください")
}

/// 押している修飾キーの名前。並びは、いつも同じ。
pub fn held(ctrl: bool, alt: bool, shift: bool, win: bool) -> Vec<&'static str> {
    [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (win, "Win")]
        .into_iter()
        .filter_map(|(down, name)| down.then_some(name))
        .collect()
}

/// 押されたキーの名前(`Ctrl`・`C` など)。使えなかったキーを、画面に出すため。
pub fn names(p: Pressed) -> Vec<String> {
    let mut key = p.key.to_owned();
    if let Some(first) = key.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let held = held(p.ctrl, p.alt, p.shift, p.win);
    held.into_iter().map(String::from).chain([key]).collect()
}

/// 同じキーを使っていると分かっているアプリの機能。選ぶのは止めない。
pub fn clash(key: VoiceKey) -> Option<&'static str> {
    let VoiceKey::Combo(combo) = key else {
        return None;
    };
    Some(match combo.to_string().as_str() {
        "Ctrl+Alt+H" => "Claude アプリの、下のバーの表示の切り替え",
        "Ctrl+Shift+H" => {
            "VS Code の「フォルダーを指定して置換」、Discord の「ヘルプ」、Word の隠し文字"
        }
        "Ctrl+Shift+C" | "Ctrl+Shift+V" => "ターミナルのコピー・貼り付け",
        "Ctrl+Shift+N" => "ブラウザーのシークレット ウィンドウ、VS Code の新しいウィンドウ",
        "Ctrl+Shift+T" => "ブラウザーと VS Code の、閉じたタブを開き直す機能",
        "Ctrl+Shift+W" => "ブラウザーと VS Code の、ウィンドウを閉じる機能",
        "Ctrl+Shift+P" => "VS Code のコマンド パレット",
        "Ctrl+Shift+F" => "VS Code の、フォルダー全体の検索",
        _ => return None,
    })
}

/// いま押されている数字のキー。Shift と一緒だと、GPUI は記号(`!` など)の名前で知らせるため。
#[cfg(windows)]
pub fn held_digit() -> Option<char> {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
    ('0'..='9').find(|c| {
        // SAFETY: 数値を渡して、キーの状態を読むだけ
        unsafe { GetKeyState(*c as i32) < 0 }
    })
}

#[cfg(not(windows))]
pub fn held_digit() -> Option<char> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(mods: &str, key: &str) -> Result<String, &'static str> {
        choose(Pressed {
            key,
            ctrl: mods.contains('c'),
            alt: mods.contains('a'),
            shift: mods.contains('s'),
            win: mods.contains('w'),
            types_text: false,
        })
        .map(|key| key.to_string())
    }

    #[test]
    fn 決められるキー() {
        assert_eq!(press("ca", "h").unwrap(), "Ctrl+Alt+H");
        assert_eq!(press("cs", "h").unwrap(), "Ctrl+Shift+H");
        assert_eq!(press("cs", "7").unwrap(), "Ctrl+Shift+7");
        assert_eq!(press("ca", "f12").unwrap(), "Ctrl+Alt+F12");
        assert_eq!(press("c", "space").unwrap(), "Ctrl+Space");
    }

    #[test]
    fn 決められないキーは_わけを出す() {
        for (mods, key, why) in [
            ("", "h", "一緒に"),
            ("s", "h", "一緒に"),
            ("a", "f4", "一緒に"),
            ("c", "c", "コピー"),
            ("c", "f7", "ユーザー辞書"),
            ("wc", "h", "Windows"),
            ("ca", "delete", "Windows"),
            ("cas", "h", "片方"),
            ("cs", "enter", "文字・数字"),
            ("cs", "f13", "文字・数字"),
            ("cs", "!", "文字・数字"),
        ] {
            let refused = press(mods, key).unwrap_err();
            assert!(refused.contains(why), "{mods} {key}: {refused}");
        }
        let altgr = Pressed {
            key: "q",
            ctrl: true,
            alt: true,
            types_text: true,
            ..Pressed::default()
        };
        assert!(choose(altgr).unwrap_err().contains("文字を打つ"));
    }

    #[test]
    fn 分かっているぶつかりを知らせる() {
        let clash_of = |alt, key| clash(VoiceKey::Combo(KeyCombo::new(alt, key).unwrap()));
        assert!(clash_of(true, "h").unwrap().contains("Claude"));
        assert!(clash_of(false, "h").unwrap().contains("Discord"));
        assert_eq!(clash_of(true, "j"), None);
        assert_eq!(clash(VoiceKey::CtrlSpace), None);
    }

    #[test]
    fn 押したキーの名前() {
        assert_eq!(held(true, true, false, false), ["Ctrl", "Alt"]);
        assert!(held(false, false, false, false).is_empty());
        let of = |key, ctrl| {
            names(Pressed {
                key,
                ctrl,
                ..Pressed::default()
            })
            .join("+")
        };
        assert_eq!(of("c", true), "Ctrl+C");
        assert_eq!(of("enter", false), "Enter");
        assert_eq!(of("f5", true), "Ctrl+F5");
        assert_eq!(of("あ", false), "あ");
    }
}
