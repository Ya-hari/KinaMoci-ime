//! 打ち間違いを混ぜる。1 つの文に 1 か所。種類は、隣のキー・抜け・余計な 1 文字・入れ替え。

use crate::fuzzy::adjacent;

pub const KINDS: [&str; 4] = ["隣のキー", "抜け", "余計", "入れ替え"];

pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: usize) -> usize {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn neighbor(rng: &mut Rng, c: u8) -> u8 {
    let keys: Vec<u8> = (b'a'..=b'z').filter(|&k| adjacent(k, c)).collect();
    if keys.is_empty() {
        c
    } else {
        keys[rng.below(keys.len())]
    }
}

/// `romaji` に `kind` の打ち間違いを 1 つ入れる。
pub fn typo(rng: &mut Rng, romaji: &str, kind: usize) -> String {
    let original = romaji.as_bytes();
    for _ in 0..100 {
        let mut s = original.to_vec();
        let at = rng.below(s.len());
        if !s[at].is_ascii_lowercase() {
            continue;
        }
        match kind {
            0 => s[at] = neighbor(rng, s[at]),
            1 => {
                s.remove(at);
            }
            2 => {
                // 隣のキーを一緒に押すか、同じキーを 2 度押す
                let c = if rng.below(2) == 0 {
                    neighbor(rng, s[at])
                } else {
                    s[at]
                };
                s.insert(at + 1, c);
            }
            _ => {
                if at + 1 < s.len() {
                    s.swap(at, at + 1);
                }
            }
        }
        if s != original && !s.is_empty() {
            return String::from_utf8_lossy(&s).into_owned();
        }
    }
    romaji.to_string()
}
