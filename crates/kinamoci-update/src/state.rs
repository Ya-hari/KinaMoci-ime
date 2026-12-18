//! 確かめた時刻と、知らせた版・「あとで」を押した版の記録(`%LOCALAPPDATA%\KinaMoci\update-state.json`)。
//!
//! - サインインのときの確かめは、1 日 1 回まで
//! - 同じ版の通知は 1 回だけ
//! - 「あとで」を押した版は、設定画面の案内も出さない。次の版が出たら、また知らせる

use std::path::Path;

use semver::Version;
use serde::{Deserialize, Serialize};

/// 1 日(秒)
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// 最後に確かめた時刻(UNIX 時刻、秒)
    #[serde(default)]
    pub last_check: Option<u64>,
    /// 通知を出した版
    #[serde(default)]
    pub notified: Option<String>,
    /// 「あとで」を押した版
    #[serde(default)]
    pub snoozed: Option<String>,
}

impl State {
    /// 読む。ないとき・壊れているときは、空の記録(確かめ直すだけで、害はない)
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// 書く。途中で止まっても壊れないように、別の名前に書いてから置き換える
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(&tmp, path)
    }

    /// サインインのときに確かめてよいか(前の確かめから 1 日たったか)。
    /// 時計が戻って、前の時刻が未来になっているときも、確かめる
    pub fn check_due(&self, now: u64) -> bool {
        match self.last_check {
            None => true,
            Some(t) => t > now || now - t >= CHECK_INTERVAL_SECS,
        }
    }

    pub fn mark_checked(&mut self, now: u64) {
        self.last_check = Some(now);
    }

    /// Windows の通知を出してよいか(その版をまだ知らせておらず、「あとで」も押していない)
    pub fn should_notify(&self, version: &Version) -> bool {
        let v = version.to_string();
        self.notified.as_deref() != Some(&v) && self.snoozed.as_deref() != Some(&v)
    }

    pub fn mark_notified(&mut self, version: &Version) {
        self.notified = Some(version.to_string());
    }

    /// 「あとで」。その版のことは、次の版まで知らせない
    pub fn snooze(&mut self, version: &Version) {
        self.snoozed = Some(version.to_string());
        self.notified = Some(version.to_string());
    }

    /// 設定画面に「新しい版があります」を出してよいか
    pub fn show_in_settings(&self, version: &Version) -> bool {
        self.snoozed.as_deref() != Some(&version.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn 一日に一回() {
        let mut s = State::default();
        assert!(s.check_due(1000));
        s.mark_checked(1000);
        assert!(!s.check_due(1000 + CHECK_INTERVAL_SECS - 1));
        assert!(s.check_due(1000 + CHECK_INTERVAL_SECS));
        // 時計が戻った
        assert!(s.check_due(10));
    }

    #[test]
    fn 同じ版は一回だけ() {
        let mut s = State::default();
        assert!(s.should_notify(&v("0.6.0")));
        s.mark_notified(&v("0.6.0"));
        assert!(!s.should_notify(&v("0.6.0")));
        assert!(s.show_in_settings(&v("0.6.0")));
        assert!(s.should_notify(&v("0.6.1")));
    }

    #[test]
    fn あとでは次の版まで黙る() {
        let mut s = State::default();
        s.snooze(&v("0.6.0"));
        assert!(!s.should_notify(&v("0.6.0")));
        assert!(!s.show_in_settings(&v("0.6.0")));
        assert!(s.should_notify(&v("0.6.1")));
        assert!(s.show_in_settings(&v("0.6.1")));
    }

    #[test]
    fn 読み書き_壊れていたら空() {
        let dir =
            std::env::temp_dir().join(format!("kinamoci-update-state-{}", std::process::id()));
        let path = dir.join("update-state.json");
        assert_eq!(State::load(&path), State::default());
        let mut s = State::default();
        s.mark_checked(5);
        s.snooze(&v("0.6.0-beta.1"));
        s.save(&path).unwrap();
        assert_eq!(State::load(&path), s);
        std::fs::write(&path, "{壊れた").unwrap();
        assert_eq!(State::load(&path), State::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
