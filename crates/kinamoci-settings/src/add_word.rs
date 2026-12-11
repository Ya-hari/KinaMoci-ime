//! ユーザー辞書の「単語を登録する」窓の、起動の指定と、入力の検査(設計は #83)。
//!
//! 窓は、設定のプログラムを `--register-word <読み>` で開いたときだけ出る(`add_word_window.rs`)。
//! 入力中の Ctrl+F7 で、サーバーがこの形で開く(core #104)。読みは、省いてもよい(空の読みで開く)。
//! 設定の画面は作らず、この小さな窓だけを出す。

use std::ffi::OsString;
use std::io::{Read, Write};

use kinamoci_ipc::client::{ClientError, ControlClient};
use kinamoci_ipc::protocol::{AddUserWordsResult, UserWordInfo};

/// 品詞の選択肢(#83 の案)。先頭が、最初に選ばれているもの。
pub const PARTS: [&str; 7] = [
    "名詞",
    "人名",
    "地名",
    "組織",
    "短縮よみ",
    "顔文字",
    "そのほか",
];

/// 窓を開くときの指定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// 最初から入れておく読み(なければ空)
    pub reading: String,
}

/// 引数に `--register-word` があれば、登録の窓の指定を返す。次の引数が読み(`--` で始まるものは、読みとしない)。
pub fn from_args(args: impl Iterator<Item = OsString>) -> Option<Request> {
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let at = args.iter().position(|a| a == "--register-word")?;
    let reading = args
        .get(at + 1)
        .filter(|r| !r.starts_with("--"))
        .map(|r| r.trim().to_string())
        .unwrap_or_default();
    Some(Request { reading })
}

/// 検査を通った、登録する語。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub reading: String,
    pub surface: String,
    /// `PARTS` の何番目か
    pub part: usize,
}

/// 入力を整えて、登録できるか調べる。だめなときは、画面に出す理由を返す。
pub fn check(reading: &str, surface: &str, part: usize) -> Result<Word, &'static str> {
    let reading = reading.trim();
    let surface = surface.trim();
    if reading.is_empty() {
        return Err("読みを入れてください");
    }
    if surface.is_empty() {
        return Err("表記を入れてください");
    }
    // 辞書は、タブと改行で区切るので、入れられない
    if [reading, surface]
        .iter()
        .any(|t| t.chars().any(char::is_control))
    {
        return Err("タブや改行は入れられません");
    }
    // 辞書の読みは、ひらがなと長音だけ(サーバーも同じ決まりで断る。理由を出すため、ここでも調べる)
    if !reading
        .chars()
        .all(|c| ('\u{3041}'..='\u{3096}').contains(&c) || c == 'ー')
    {
        return Err("読みは、ひらがなで入れてください");
    }
    Ok(Word {
        reading: reading.to_string(),
        surface: surface.to_string(),
        part: part.min(PARTS.len() - 1),
    })
}

/// 登録できなかった理由(サーバーにつなげないとき)。
pub const NOT_RUNNING: &str =
    "サーバーが動いていないので登録できません。何か 1 文字入力してから、もう一度押してください";

/// 語を、サーバーのユーザー辞書に足す(`AddUserWords`)。`client` は、挨拶(`hello`)まで済ませたもの。
/// 返すのは、画面に出す一言。パイプを待つので、画面のスレッドでは呼ばない。
pub fn submit<T: Read + Write>(
    client: &mut ControlClient<T>,
    word: &Word,
) -> Result<&'static str, &'static str> {
    let info = UserWordInfo {
        reading: word.reading.clone(),
        surface: word.surface.clone(),
        pos: PARTS[word.part].to_string(),
        memo: String::new(),
        // 0 は「今日」
        day: 0,
    };
    match client.add_user_words(vec![info]) {
        Ok(result) => outcome(&result),
        Err(ClientError::Timeout) => Err("サーバーから返事がなく、登録できたか分かりません"),
        Err(ClientError::Server(_)) => {
            Err("サーバーが登録を受け付けませんでした(版が古いかもしれません)")
        }
        Err(_) => Err("サーバーとの通信に失敗しました"),
    }
}

fn outcome(result: &AddUserWordsResult) -> Result<&'static str, &'static str> {
    if result.added > 0 {
        Ok("登録しました")
    } else if result.updated > 0 {
        Ok("登録済みの語を、更新しました")
    } else {
        Err("登録できませんでした(ユーザー辞書がいっぱいかもしれません)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Option<Request> {
        from_args(list.iter().map(OsString::from))
    }

    #[test]
    fn the_window_opens_only_with_register_word() {
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["--page", "usage"]), None);
        // 前の合図(--add-word)は、もう使わない
        assert_eq!(args(&["--add-word", "--reading", "きなこ"]), None);
        assert_eq!(
            args(&["--register-word"]),
            Some(Request {
                reading: String::new()
            })
        );
    }

    #[test]
    fn the_reading_is_taken_from_the_next_argument() {
        assert_eq!(
            args(&["--register-word", " きなこ "]).unwrap().reading,
            "きなこ"
        );
        assert_eq!(args(&["--register-word", "--page"]).unwrap().reading, "");
        assert_eq!(
            args(&["--page", "about", "--register-word", "きなこ"])
                .unwrap()
                .reading,
            "きなこ"
        );
    }

    #[test]
    fn empty_and_broken_input_is_refused() {
        assert!(check("", "黄粉", 0).is_err());
        assert!(check("きなこ", "  ", 0).is_err());
        assert!(check("きな\tこ", "黄粉", 0).is_err());
        assert!(check("きなこ", "黄\n粉", 0).is_err());
    }

    #[test]
    fn good_input_is_trimmed_and_the_part_is_kept_in_range() {
        let word = check(" きなこ ", " 黄粉 ", 99).unwrap();
        assert_eq!(word.reading, "きなこ");
        assert_eq!(word.surface, "黄粉");
        assert_eq!(word.part, PARTS.len() - 1);
    }

    #[test]
    fn a_reading_must_be_hiragana() {
        assert!(check("キナコ", "黄粉", 0).is_err());
        assert!(check("kinako", "黄粉", 0).is_err());
        assert!(check("らーめん", "拉麺", 0).is_ok());
    }

    /// 本物のサーバーの処理に、名前付きパイプでつないで、辞書に入ることを確かめる(辞書は、メモリの中だけ)。
    #[cfg(windows)]
    #[test]
    fn the_word_reaches_the_server_dictionary() {
        use std::sync::Arc;
        use std::time::Duration;

        use kinamoci_server::state::ServerState;

        let pipe = format!(
            r"\\.\pipe\kinamoci-test-{}-add-word-control",
            std::process::id()
        );
        let state = Arc::new(ServerState::new("test", None));
        let server = {
            let (pipe, state) = (pipe.clone(), Arc::clone(&state));
            std::thread::spawn(move || kinamoci_server::pipe::run(&pipe, state))
        };
        let mut client = (0..100)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                ControlClient::connect_to(&pipe).ok()
            })
            .expect("サーバーにつなげません");
        client.hello("add-word-test", "0").unwrap();

        // 品詞の名前は、どれもサーバーが受け付ける
        for part in 0..PARTS.len() {
            let word = check("きなこ", &format!("黄粉{part}"), part).unwrap();
            assert_eq!(submit(&mut client, &word), Ok("登録しました"));
        }
        let again = check("きなこ", "黄粉0", 1).unwrap();
        assert_eq!(
            submit(&mut client, &again),
            Ok("登録済みの語を、更新しました")
        );

        let words = client.list_user_words().unwrap();
        assert_eq!(words.len(), PARTS.len());
        assert!(
            words
                .iter()
                .any(|w| w.surface == "黄粉0" && w.pos == "人名")
        );

        client.shutdown().unwrap();
        server.join().unwrap().unwrap();
    }
}
