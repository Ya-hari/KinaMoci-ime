//! 位置の単位を自由にしたラティス。打ったローマ字の位置を使うと、打ち間違いを直した語を混ぜられる。
//! 探索(N-best)は、`kinamoci_core::nbest` と同じ考え方で、出力の先頭の制約(Zenzai の書き直し)も付けられる。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use kinamoci_core::Converter;
use kinamoci_core::lattice::Node;
use kinamoci_dict::ngram::NgramModel;

/// 言語モデルの重み(製品と同じ)。
const LM_WEIGHT: f64 = 0.5;
/// 言語モデルで並べ替える候補の数(製品と同じ)。
const CANDIDATES: usize = 10;
const MAX_EXPANSIONS: usize = 20_000;

/// 実験用: 環境変数で上書きできる数。
pub fn knob(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}
/// 枝刈り: 1 つの位置で終わる状態は、安いほうからこの数まで。1 つの状態の「直前」も同じように絞る。
const BEAM: usize = 15;
const PREVS: usize = 5;

pub struct Graph {
    pub len: usize,
    pub nodes: Vec<Node>,
    /// `nodes` と同じ順の、かなの読み
    pub readings: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Path {
    /// (表記, 読み)
    pub words: Vec<(String, String)>,
    /// 変換のコスト + 言語モデル(小さいほど上)
    pub score: f64,
    /// 直した語([`Node::penalty`] が付いた語)を含むか
    pub edited: bool,
}

impl Path {
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.0.as_str()).collect()
    }
    pub fn reading(&self) -> String {
        self.words.iter().map(|w| w.1.as_str()).collect()
    }
}

pub fn score(model: &NgramModel, words: &[(String, String)], cost: i64) -> f64 {
    let ids: Vec<u32> = words.iter().map(|w| model.word_id(&w.0, &w.1)).collect();
    cost as f64 + LM_WEIGHT * -model.sentence_log10(&ids) * 1000.0
}

/// 出力の先頭が `prefix`(バイト列)に合うように、表記を足せるか。足せたら、合った長さ。
/// `exact` なら、出力全体が `prefix` と同じでなければならない。
fn advance(prefix: &[u8], at: usize, surface: &str, exact: bool) -> Option<usize> {
    let rest = &prefix[at..];
    let s = surface.as_bytes();
    if s.len() <= rest.len() {
        rest.starts_with(s).then_some(at + s.len())
    } else {
        (!exact && s.starts_with(rest)).then_some(prefix.len())
    }
}

impl Graph {
    /// 言語モデルで並べ替えた N-best。`prefix` があれば、出力がそれで始まる並びだけ。
    pub fn search(
        &self,
        converter: &Converter,
        model: &NgramModel,
        prefix: &[u8],
        exact: bool,
    ) -> Vec<Path> {
        let (beam, prevs_max, candidates) = (
            knob("TYPO_BEAM", BEAM),
            knob("TYPO_PREVS", PREVS),
            knob("TYPO_CANDS", CANDIDATES),
        );
        // 状態 = (節点, そこまでで制約に合った長さ)
        let mut starts: Vec<Vec<usize>> = vec![Vec::new(); self.len + 1];
        let mut ends: Vec<Vec<usize>> = vec![Vec::new(); self.len + 1];
        for (i, n) in self.nodes.iter().enumerate() {
            starts[n.start].push(i);
        }
        // (節点, 合った長さ, 前向きのコスト, 前の状態)
        let mut states: Vec<(usize, usize, i64, Vec<usize>)> = Vec::new();
        for pos in 0..self.len {
            let mut here: HashMap<(usize, usize), usize> = HashMap::new();
            let first_new = states.len();
            ends[pos].sort_unstable_by_key(|&s| (states[s].2, s));
            ends[pos].truncate(beam);
            for &id in &starts[pos] {
                let node = &self.nodes[id];
                let word = node.total_cost();
                let prevs: Vec<usize> = if pos == 0 {
                    vec![usize::MAX]
                } else {
                    ends[pos].clone()
                };
                for p in prevs {
                    let (at, cost) = if p == usize::MAX {
                        (0, converter.bos_cost(node) + word)
                    } else {
                        let (pn, at, c, _) = &states[p];
                        (
                            *at,
                            c + converter.transition_cost(&self.nodes[*pn], node) + word,
                        )
                    };
                    let Some(next) = advance(prefix, at, &node.surface, exact) else {
                        continue;
                    };
                    let state = *here.entry((id, next)).or_insert_with(|| {
                        states.push((id, next, i64::MAX, Vec::new()));
                        states.len() - 1
                    });
                    states[state].2 = states[state].2.min(cost);
                    if p != usize::MAX {
                        states[state].3.push(p);
                    }
                }
            }
            drop(here);
            // 直前を、安い順に絞る
            for s in first_new..states.len() {
                let id = states[s].0;
                let mut prevs = std::mem::take(&mut states[s].3);
                if prevs.len() > prevs_max {
                    prevs.sort_by_cached_key(|&p| {
                        let (pn, _, c, _) = &states[p];
                        (
                            c + converter.transition_cost(&self.nodes[*pn], &self.nodes[id]),
                            p,
                        )
                    });
                    prevs.truncate(prevs_max);
                }
                prevs.shrink_to_fit();
                states[s].3 = prevs;
                ends[self.nodes[id].end].push(s);
            }
        }

        // 後ろから、安い順に取り出す
        let mut arena: Vec<(usize, Option<usize>, i64)> = Vec::new();
        let mut heap = BinaryHeap::new();
        for &s in &ends[self.len] {
            let (id, at, cost, _) = &states[s];
            if *at != prefix.len() {
                continue;
            }
            let back = converter.eos_cost(&self.nodes[*id]);
            heap.push(Reverse((cost + back, arena.len())));
            arena.push((s, None, back));
        }
        let mut found: Vec<Path> = Vec::new();
        let mut seen = HashSet::new();
        let mut expansions = 0;
        while let Some(Reverse((estimate, index))) = heap.pop() {
            expansions += 1;
            if expansions > MAX_EXPANSIONS || found.len() == candidates {
                break;
            }
            let (s, _, back) = arena[index];
            let id = states[s].0;
            let node = &self.nodes[id];
            if node.start == 0 {
                let mut words = Vec::new();
                let mut edited = false;
                let mut current = Some(index);
                while let Some(i) = current {
                    let id = states[arena[i].0].0;
                    edited |= self.nodes[id].penalty > 0;
                    words.push((self.nodes[id].surface.clone(), self.readings[id].clone()));
                    current = arena[i].1;
                }
                let path = Path {
                    score: score(model, &words, estimate),
                    words,
                    edited,
                };
                if seen.insert(path.text()) {
                    found.push(path);
                }
                continue;
            }
            let after = back + node.total_cost();
            for &p in &states[s].3 {
                let (pn, _, cost, _) = &states[p];
                let back = after + converter.transition_cost(&self.nodes[*pn], node);
                heap.push(Reverse((cost + back, arena.len())));
                arena.push((p, Some(index), back));
            }
        }
        found.sort_by(|a, b| a.score.total_cmp(&b.score));
        found
    }
}
