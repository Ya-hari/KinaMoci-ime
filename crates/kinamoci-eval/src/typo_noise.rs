//! 打ち間違いを混ぜる。種類は、隣のキー・抜け・余計な 1 文字・入れ替え(どれも 1 か所)と、近い 2 か所。

/// キーボードで隣り合うキーか(JIS の QWERTY)。
pub fn adjacent(a: u8, b: u8) -> bool {
    let pos = |c: u8| -> Option<(f32, f32)> {
        ["1234567890-^", "qwertyuiop", "asdfghjkl", "zxcvbnm"]
            .iter()
            .enumerate()
            .find_map(|(row, keys)| {
                keys.bytes()
                    .position(|k| k == c)
                    .map(|col| (col as f32 + [0.0, 0.5, 0.75, 1.25][row], row as f32))
            })
    };
    match (pos(a), pos(b)) {
        (Some((x1, y1)), Some((x2, y2))) => {
            a != b && (x1 - x2).abs() <= 1.0 && (y1 - y2).abs() <= 1.0
        }
        _ => false,
    }
}

#[allow(dead_code)]
pub const KINDS: [&str; 5] = ["隣のキー", "抜け", "余計", "入れ替え", "近い2か所"];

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

/// `s` の `lo..hi` のどこかに、`kind` の打ち間違いを 1 つ入れる。入れた位置も返す。
fn once(rng: &mut Rng, s: &[u8], kind: usize, lo: usize, hi: usize) -> Option<(Vec<u8>, usize)> {
    for _ in 0..100 {
        let mut t = s.to_vec();
        let at = lo + rng.below((hi - lo).max(1));
        if at >= t.len() || !t[at].is_ascii_lowercase() {
            continue;
        }
        match kind {
            0 => t[at] = neighbor(rng, t[at]),
            1 => {
                t.remove(at);
            }
            2 => {
                // 隣のキーを一緒に押すか、同じキーを 2 度押す
                let c = if rng.below(2) == 0 {
                    neighbor(rng, t[at])
                } else {
                    t[at]
                };
                t.insert(at + 1, c);
            }
            _ => {
                if at + 1 < t.len() {
                    t.swap(at, at + 1);
                }
            }
        }
        if t != s && !t.is_empty() {
            return Some((t, at));
        }
    }
    None
}

/// `romaji` に `kind` の打ち間違いを入れる。最後の種類は、近い 2 か所(同じ語の中を想定)。
pub fn typo(rng: &mut Rng, romaji: &str, kind: usize) -> String {
    let original = romaji.as_bytes();
    let first_kind = if kind < 4 { kind } else { rng.below(4) };
    let Some((once_done, at)) = once(rng, original, first_kind, 0, original.len()) else {
        return romaji.to_string();
    };
    if kind < 4 {
        return String::from_utf8_lossy(&once_done).into_owned();
    }
    // 2 か所目は、1 か所目のすぐ近く
    let lo = at.saturating_sub(3);
    let hi = (at + 4).min(once_done.len());
    let second = rng.below(4);
    match once(rng, &once_done, second, lo, hi) {
        Some((t, _)) => String::from_utf8_lossy(&t).into_owned(),
        None => String::from_utf8_lossy(&once_done).into_owned(),
    }
}
