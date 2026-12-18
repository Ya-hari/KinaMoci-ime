//! KinaMoci の更新の確かめ。設定画面のプログラム(`kinamoci-settings`)だけが使う。
//! IME 本体(DLL・サーバー)は、ネットにつながない。
//!
//! - [`check`]: GitHub のリリースの一覧を読み、知らせる版を選ぶ(読むだけで、送るものはない)
//! - [`download_and_verify`]: setup.exe をダウンロードし、ハッシュと来歴の証明で本物かを確かめる
//! - [`State`]: 1 日 1 回、同じ版は 1 回、「あとで」の記録
//! - [`parse_link`]: 通知のボタンから届く `kinamoci:` のリンク
//!
//! 入れる(setup.exe を動かす)のは、画面で持ち主が押したときだけ。この crate は動かさない。
//! 計画は docs/update.md。

pub mod channel;
pub mod http;
pub mod link;
pub mod release;
pub mod state;
pub mod verify;

use std::fmt;
use std::path::{Path, PathBuf};

pub use channel::Channel;
pub use link::{Link, parse_link};
pub use release::{Candidate, RELEASES_PAGE};
pub use semver::Version;
pub use state::State;
pub use verify::VerifyError;

/// 一覧の JSON の上限
const MAX_LIST_BYTES: u64 = 4 * 1024 * 1024;
/// SHA256SUMS.txt・証明の束の上限
const MAX_SMALL_BYTES: u64 = 1024 * 1024;
/// setup.exe の上限(今は約 80 MB)
const MAX_SETUP_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug)]
pub enum UpdateError {
    Http(http::HttpError),
    /// 一覧や添付が読めない形
    Parse(String),
    Verify(VerifyError),
    Io(std::io::Error),
}

impl UpdateError {
    /// 画面で「手で入れてください」とリリースのページ([`RELEASES_PAGE`])を案内するか
    pub fn suggests_manual_install(&self) -> bool {
        matches!(self, Self::Verify(e) if e.suggests_manual_install())
    }
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(e) => e.fmt(f),
            Self::Parse(e) => write!(f, "読めない形です: {e}"),
            Self::Verify(e) => e.fmt(f),
            Self::Io(e) => write!(f, "ファイルを書けません: {e}"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<http::HttpError> for UpdateError {
    fn from(e: http::HttpError) -> Self {
        Self::Http(e)
    }
}

impl From<std::io::Error> for UpdateError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// 今の版。ビルドのときに `KINAMOCI_VERSION`(先行版の `0.6.0-beta.1` など)が渡されていれば、それを使う
pub fn current_version() -> Version {
    let s = option_env!("KINAMOCI_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    Version::parse(s)
        .unwrap_or_else(|_| Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo の版は semver"))
}

/// リリースの一覧を読み、知らせる版を選ぶ。なければ `None`
pub fn check(current: &Version, channel: Channel) -> Result<Option<Candidate>, UpdateError> {
    let mut body = Vec::new();
    http::get(
        release::RELEASES_URL,
        "application/vnd.github+json",
        MAX_LIST_BYTES,
        &mut body,
    )?;
    let text = String::from_utf8(body).map_err(|e| UpdateError::Parse(e.to_string()))?;
    let list = release::parse_releases(&text).map_err(|e| UpdateError::Parse(e.to_string()))?;
    Ok(release::pick(&list, current, channel))
}

/// `dir\<版>\` に setup.exe をダウンロードし、確かめる。確かめが通ったときだけ、setup.exe の場所を返す。
/// 通らなければ、ダウンロードしたものを消す
pub fn download_and_verify(c: &Candidate, dir: &Path) -> Result<PathBuf, UpdateError> {
    let dir = dir.join(c.version.to_string());
    std::fs::create_dir_all(&dir)?;
    let result = download_into(c, &dir);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

fn download_into(c: &Candidate, dir: &Path) -> Result<PathBuf, UpdateError> {
    let sums = fetch_text(&c.sums.browser_download_url)?;
    let bundle = fetch_text(&c.bundle.browser_download_url)?;

    if c.setup.size > MAX_SETUP_BYTES {
        return Err(http::HttpError::TooLarge.into());
    }
    let part = dir.join(format!("{}.part", c.setup.name));
    {
        let mut file = std::io::BufWriter::new(std::fs::File::create(&part)?);
        let n = http::get(
            &c.setup.browser_download_url,
            "application/octet-stream",
            c.setup.size,
            &mut file,
        )?;
        std::io::Write::flush(&mut file)?;
        if n != c.setup.size {
            return Err(UpdateError::Parse(format!(
                "大きさが合いません({n} / {})",
                c.setup.size
            )));
        }
    }
    verify::verify_download(&part, &c.setup.name, &sums, &bundle).map_err(UpdateError::Verify)?;
    let setup = dir.join(&c.setup.name);
    std::fs::rename(&part, &setup)?;
    Ok(setup)
}

fn fetch_text(url: &str) -> Result<String, UpdateError> {
    let mut body = Vec::new();
    http::get(url, "application/octet-stream", MAX_SMALL_BYTES, &mut body)?;
    String::from_utf8(body).map_err(|e| UpdateError::Parse(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 今の版を読める() {
        let v = current_version();
        assert!(v.major > 0 || v.minor > 0);
    }
}
