//! やり方 A(ルール): 隣のキー・抜け・余計な 1 文字・入れ替えを、コストを足して探索に混ぜる。
//!
//! 打ったローマ字の上で、1 拍ずつ「そのまま」か「1 か所直して」読み、辞書のトライを同時にたどる。
//! 直すのは、1 語につき 1 か所まで。語をまたぐ入れ替えは扱わない。

use std::collections::HashMap;

use kinamoci_core::Converter;
use kinamoci_core::converter::UNKNOWN_COST;
use kinamoci_core::lattice::{Node, Origin};
use kinamoci_core::romaji::RomajiTable;
use kinamoci_dict::kana;
use kinamoci_dict::trie::NodeId;

use crate::graph::Graph;

/// 直した語は、読み 2 文字以上で、同じ範囲ではコストの安いほうからこの数まで。
const EDITED_PER_SPAN: usize = 8;

/// キーボードで隣り合うキーか(QWERTY)。
pub fn adjacent(a: u8, b: u8) -> bool {
    let pos = |c: u8| -> Option<(f32, f32)> {
        ["1234567890-", "qwertyuiop", "asdfghjkl", "zxcvbnm"]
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

#[derive(Clone)]
struct Step {
    next: usize,
    /// 次の拍の先頭に戻す 1 文字(拍の境目の入れ替え)
    carry: Option<u8>,
    kana: String,
    edit: bool,
}

pub struct Fuzzy {
    rules: Vec<(Vec<u8>, String, usize)>,
}

impl Fuzzy {
    pub fn new(table: &RomajiTable) -> Fuzzy {
        let mut rules: Vec<_> = table
            .rules()
            .filter(|(i, r)| i.is_ascii() && r.output.chars().all(|c| kana::code_of(c).is_some()))
            .map(|(i, r)| (i.as_bytes().to_vec(), r.output.clone(), r.rest.len()))
            .collect();
        rules.sort();
        Fuzzy { rules }
    }

    fn steps(&self, typed: &[u8], at: usize, carry: Option<u8>) -> Vec<Step> {
        let mut s: Vec<u8> = carry.into_iter().collect();
        s.extend_from_slice(&typed[at..]);
        // `s` の中の長さを、`typed` の位置にする
        let to = |n: usize| at + n - usize::from(carry.is_some());
        let mut out = Vec::new();
        if s.is_empty() {
            return out;
        }
        let step = |n: usize, kana: &str, edit: bool| Step {
            next: to(n),
            carry: None,
            kana: kana.to_string(),
            edit,
        };
        // 単独の n は「ん」
        if s[0] == b'n' && !s.get(1).is_some_and(|c| b"aiueony".contains(c)) {
            out.push(step(1, "ん", false));
        }
        for (r, kana, rest) in &self.rules {
            let n = r.len();
            let used = n - rest;
            if s.starts_with(r) {
                out.push(step(used, kana, false));
                continue;
            }
            if *rest > 0 {
                continue;
            }
            // 隣のキー
            if s.len() >= n {
                let diff: Vec<usize> = (0..n).filter(|&i| s[i] != r[i]).collect();
                if diff.len() == 1 && adjacent(s[diff[0]], r[diff[0]]) {
                    out.push(step(n, kana, true));
                }
                // 拍の中の入れ替え
                if diff.len() == 2
                    && diff[1] == diff[0] + 1
                    && s[diff[0]] == r[diff[1]]
                    && s[diff[1]] == r[diff[0]]
                {
                    out.push(step(n, kana, true));
                }
            }
            // 抜け
            if n >= 2 {
                if (0..n).any(|k| {
                    let mut less = r.clone();
                    less.remove(k);
                    s.starts_with(&less)
                }) {
                    out.push(step(n - 1, kana, true));
                }
            } else if carry.is_none() {
                // 母音 1 打の抜け
                out.push(step(0, kana, true));
            }
            // 余計な 1 文字(拍の前か中)
            if s.len() > n
                && (0..n).any(|k| {
                    let mut less = s[..=n].to_vec();
                    less.remove(k);
                    less == *r
                })
            {
                out.push(step(n + 1, kana, true));
            }
            // 拍の境目の入れ替え(この拍の最後の字が、次の字と入れ替わった)
            if s.len() > n && s[..n - 1] == r[..n - 1] && s[n] == r[n - 1] && s[n - 1] != r[n - 1] {
                out.push(Step {
                    next: to(n + 1),
                    carry: Some(s[n - 1]),
                    kana: kana.clone(),
                    edit: true,
                });
            }
        }
        // 直すのは、英字と「-」だけ(記号や数字は、打ったまま)
        out.retain(|s| {
            !s.edit
                || typed[at..s.next.max(at)]
                    .iter()
                    .all(|c| c.is_ascii_lowercase() || *c == b'-')
        });
        out
    }

    /// 打ったローマ字 `typed` のラティス。直した語には `penalty` を足す。
    pub fn graph(&self, converter: &Converter, typed: &str, penalty: i16) -> Graph {
        let typed = typed.as_bytes();
        let len = typed.len();
        let mut cache: HashMap<(usize, Option<u8>), Vec<Step>> = HashMap::new();
        let mut reach = vec![false; len + 1];
        reach[0] = true;
        // (始まり, 終わり, 辞書, 語のまとまり) → (直したか, 読み)
        let mut words: HashMap<(usize, usize, usize, u32), (bool, String)> = HashMap::new();
        let mut unknown: HashMap<(usize, usize, String), ()> = HashMap::new();
        let dictionaries = converter.dictionaries();
        for start in 0..len {
            if !reach[start] {
                continue;
            }
            let roots: Vec<Option<NodeId>> =
                dictionaries.iter().map(|d| Some(d.trie().root())).collect();
            let mut stack = vec![(start, None::<u8>, false, String::new(), roots)];
            let mut seen = std::collections::HashSet::new();
            while let Some((at, carry, edited, reading, tries)) = stack.pop() {
                let steps = cache
                    .entry((at, carry))
                    .or_insert_with(|| self.steps(typed, at, carry))
                    .clone();
                // 語の末尾の余計な 1 文字
                if !reading.is_empty()
                    && !edited
                    && carry.is_none()
                    && at < len
                    && typed[at].is_ascii_lowercase()
                {
                    for (d, node) in tries.iter().enumerate() {
                        if let Some(group) = node.and_then(|n| dictionaries[d].trie().value(n)) {
                            reach[at + 1] = true;
                            words
                                .entry((start, at + 1, d, group))
                                .or_insert((true, reading.clone()));
                        }
                    }
                }
                // 辞書にない 1 拍(そのまま打った場合だけ)
                if reading.is_empty() {
                    let mut exact = false;
                    for s in steps
                        .iter()
                        .filter(|s| !s.edit && s.carry.is_none() && s.next > at)
                    {
                        exact = true;
                        reach[s.next] = true;
                        unknown.insert((start, s.next, s.kana.clone()), ());
                    }
                    if !exact {
                        reach[start + 1] = true;
                        let c = char::from(typed[start]);
                        let wide = char::from_u32(u32::from(c) + 0xFEE0).unwrap_or(c);
                        unknown.insert((start, start + 1, wide.to_string()), ());
                    }
                }
                for s in steps {
                    if (s.edit && edited) || (s.next == at && reading.is_empty() && at != start) {
                        continue;
                    }
                    let mut next = tries.clone();
                    for c in s.kana.chars() {
                        let code = kana::code_of(c);
                        for (d, node) in next.iter_mut().enumerate() {
                            *node = node
                                .zip(code)
                                .and_then(|(n, c)| dictionaries[d].trie().step(n, c));
                        }
                    }
                    if next.iter().all(Option::is_none) {
                        continue;
                    }
                    let reading = format!("{reading}{}", s.kana);
                    let edited = edited || s.edit;
                    if s.carry.is_none() && s.next > start {
                        for (d, node) in next.iter().enumerate() {
                            if let Some(group) = node.and_then(|n| dictionaries[d].trie().value(n))
                            {
                                reach[s.next] = true;
                                let entry = words
                                    .entry((start, s.next, d, group))
                                    .or_insert_with(|| (edited, reading.clone()));
                                if entry.0 && !edited {
                                    *entry = (false, reading.clone());
                                }
                            }
                        }
                    }
                    if seen.insert((s.next, s.carry, edited, reading.clone())) {
                        stack.push((s.next, s.carry, edited, reading, next));
                    }
                }
            }
        }

        // 辞書にない語の品詞
        let (left_id, right_id) = {
            let lattice = converter.lattice("\u{3041}");
            let node = lattice
                .nodes()
                .iter()
                .find(|n| n.origin == Origin::Unknown)
                .expect("unknown");
            (node.left_id, node.right_id)
        };
        let mut graph = Graph {
            len,
            nodes: Vec::new(),
            readings: Vec::new(),
        };
        let mut words: Vec<_> = words.into_iter().collect();
        words.sort();
        let mut edited_nodes: HashMap<(usize, usize), Vec<(Node, String)>> = HashMap::new();
        for ((start, end, d, group), (edited, reading)) in words {
            if edited && reading.chars().count() < 2 {
                continue;
            }
            for entry in dictionaries[d].entries(group) {
                let node = Node {
                    start,
                    end,
                    surface: entry.surface.to_string(),
                    left_id: entry.left_id,
                    right_id: entry.right_id,
                    cost: entry.cost,
                    penalty: if edited { penalty } else { 0 },
                    origin: Origin::Dictionary {
                        dictionary: d,
                        source: entry.source,
                    },
                };
                if edited {
                    edited_nodes
                        .entry((start, end))
                        .or_default()
                        .push((node, reading.clone()));
                } else {
                    graph.nodes.push(node);
                    graph.readings.push(reading.clone());
                }
            }
        }
        let mut spans: Vec<_> = edited_nodes.into_iter().collect();
        spans.sort_by_key(|s| s.0);
        for (_, mut list) in spans {
            list.sort_by_key(|(n, _)| n.cost);
            for (node, reading) in list.into_iter().take(EDITED_PER_SPAN) {
                graph.nodes.push(node);
                graph.readings.push(reading);
            }
        }
        let mut unknown: Vec<_> = unknown.into_keys().collect();
        unknown.sort();
        for (start, end, surface) in unknown {
            graph.nodes.push(Node {
                start,
                end,
                surface: surface.clone(),
                left_id,
                right_id,
                cost: UNKNOWN_COST,
                penalty: 0,
                origin: Origin::Unknown,
            });
            graph.readings.push(surface);
        }
        graph
    }
}
