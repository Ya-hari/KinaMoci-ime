//! 候補ウィンドウの、並べる行・ページ・位置の計算。OS の API を呼ばない(窓そのものは `candidate_window.rs`)。

use std::ops::Range;

use kinamoci_ipc::ime::{Candidates, CandidatesKind};

/// 一度に出す候補の数(数字キーで選ぶ範囲と同じ)。
pub use kinamoci_core::session::PAGE_SIZE;

/// 画面の上の四角(物理的な座標。`right`・`bottom` は、含まない端)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `selected` を含むページの、候補の範囲。`selected` が範囲の外なら、最後の候補を選んでいると見なす。
pub fn page(count: usize, selected: usize) -> Range<usize> {
    if count == 0 {
        return 0..0;
    }
    let start = selected.min(count - 1) / PAGE_SIZE * PAGE_SIZE;
    start..(start + PAGE_SIZE).min(count)
}

/// 窓の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// 変換中。数字キーで選ぶ番号を付けて、ページに分ける
    Conversion,
    /// 入力中。前に変換候補、`prediction_start` から後ろに予測を並べる(`docs/prediction.md`)。
    /// 番号は付けない(入力中の数字キーは、文字として打つため)
    Input { prediction_start: usize },
}

/// サーバーの指定から、強調する行と、窓の種類を決める。
pub fn selection_and_style(candidates: &Candidates) -> (Option<usize>, Style) {
    let selected = (!candidates.unselected).then_some(candidates.selected);
    let style = match candidates.kind {
        CandidatesKind::Conversion => Style::Conversion,
        CandidatesKind::Input => Style::Input {
            prediction_start: candidates.prediction_start,
        },
    };
    (selected, style)
}

/// 窓の 1 行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    /// 右に薄く出す、選ぶためのキー
    pub hint: Option<&'static str>,
}

/// 窓に並べる内容。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    pub rows: Vec<Row>,
    /// 強調する行。`None` なら、どれも選んでいない
    pub selected: Option<usize>,
    /// この行の上に、区切りの線を引く
    pub separator: Option<usize>,
    /// 下に出す「何番目/全部」
    pub footer: Option<String>,
}

/// `items` のうち、窓に出す行を決める。`selected` は `items` の添字(`None` は、選んでいない)。
pub fn lines(items: &[String], selected: Option<usize>, style: Style) -> Lines {
    if items.is_empty() {
        return Lines::default();
    }
    let selected = selected.map(|s| s.min(items.len() - 1));
    match style {
        Style::Conversion => {
            let selected = selected.unwrap_or(0);
            let page = page(items.len(), selected);
            Lines {
                rows: items[page.clone()]
                    .iter()
                    .zip(1..)
                    // 数字キーで選ぶときの番号を付ける
                    .map(|(item, number)| Row {
                        text: format!("{number}  {item}"),
                        hint: None,
                    })
                    .collect(),
                selected: Some(selected - page.start),
                separator: None,
                // ページの番号と間違えないように、「候補」を付ける
                footer: (items.len() > PAGE_SIZE)
                    .then(|| format!("候補 {}/{}", selected + 1, items.len())),
            }
        }
        Style::Input { prediction_start } => {
            let start = prediction_start.min(items.len());
            Lines {
                rows: items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| Row {
                        text: item.clone(),
                        // それぞれの区分の、最初の行にだけ、キーを出す
                        hint: if i == start {
                            Some("Tab")
                        } else if i == 0 {
                            Some("Space")
                        } else {
                            None
                        },
                    })
                    .collect(),
                selected,
                separator: (start > 0 && start < items.len()).then_some(start),
                footer: None,
            }
        }
    }
}

/// 窓の左上の位置。入力中の文字(`anchor`)のすぐ下に出す。下に入らなければ、すぐ上。
/// 画面の作業領域(`work`)から、はみ出さないようにする。
pub fn place(anchor: Rect, width: i32, height: i32, work: Rect) -> (i32, i32) {
    let below = anchor.bottom;
    let above = anchor.top - height;
    let y = if below + height <= work.bottom || above < work.top {
        below.min(work.bottom - height).max(work.top)
    } else {
        above.min(work.bottom - height)
    };
    let x = anchor.left.min(work.right - width).max(work.left);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    fn at(left: i32, top: i32) -> Rect {
        Rect {
            left,
            top,
            right: left + 50,
            bottom: top + 20,
        }
    }

    #[test]
    fn the_page_follows_the_selection() {
        assert_eq!(page(0, 0), 0..0);
        assert_eq!(page(3, 0), 0..3);
        assert_eq!(page(12, 8), 0..9);
        assert_eq!(page(12, 9), 9..12);
        assert_eq!(page(12, 99), 9..12);
    }

    fn items(count: usize) -> Vec<String> {
        (1..=count).map(|i| format!("語{i}")).collect()
    }

    fn texts(lines: &Lines) -> Vec<(&str, Option<&str>)> {
        lines
            .rows
            .iter()
            .map(|r| (r.text.as_str(), r.hint))
            .collect()
    }

    #[test]
    fn the_servers_keys_choose_the_window() {
        let mut candidates = Candidates {
            items: items(3),
            selected: 1,
            ..Candidates::default()
        };
        // 古いサーバーは、足したキーを送らない(変換中の窓になる)
        assert_eq!(
            selection_and_style(&candidates),
            (Some(1), Style::Conversion)
        );
        candidates.kind = CandidatesKind::Input;
        candidates.prediction_start = 1;
        candidates.unselected = true;
        assert_eq!(
            selection_and_style(&candidates),
            (
                None,
                Style::Input {
                    prediction_start: 1
                }
            )
        );
    }

    #[test]
    fn the_conversion_window_numbers_the_page() {
        let shown = lines(&items(11), Some(9), Style::Conversion);
        assert_eq!(texts(&shown), [("1  語10", None), ("2  語11", None)]);
        assert_eq!(shown.selected, Some(0));
        assert_eq!(shown.footer.as_deref(), Some("候補 10/11"));
        assert_eq!(lines(&items(3), Some(0), Style::Conversion).footer, None);
    }

    #[test]
    fn the_input_window_separates_candidates_from_predictions() {
        let style = Style::Input {
            prediction_start: 2,
        };
        let shown = lines(&items(5), None, style);
        assert_eq!(
            texts(&shown),
            [
                ("語1", Some("Space")),
                ("語2", None),
                ("語3", Some("Tab")),
                ("語4", None),
                ("語5", None),
            ]
        );
        assert_eq!(shown.selected, None);
        assert_eq!(shown.separator, Some(2));
        assert_eq!(shown.footer, None);
        assert_eq!(lines(&items(5), Some(3), style).selected, Some(3));
    }

    #[test]
    fn with_only_predictions_or_only_candidates_there_is_no_separator() {
        let only_predictions = lines(
            &items(3),
            None,
            Style::Input {
                prediction_start: 0,
            },
        );
        assert_eq!(only_predictions.separator, None);
        assert_eq!(only_predictions.rows[0].hint, Some("Tab"));
        let only_candidates = lines(
            &items(2),
            None,
            Style::Input {
                prediction_start: 2,
            },
        );
        assert_eq!(only_candidates.separator, None);
        assert_eq!(only_candidates.rows[0].hint, Some("Space"));
        assert_eq!(lines(&[], None, Style::Conversion), Lines::default());
    }

    #[test]
    fn it_opens_below_the_text() {
        assert_eq!(place(at(100, 200), 300, 400, WORK), (100, 220));
    }

    #[test]
    fn it_opens_above_when_there_is_no_room_below() {
        assert_eq!(place(at(100, 900), 300, 400, WORK), (100, 500));
    }

    #[test]
    fn it_stays_on_the_screen() {
        // 右端
        assert_eq!(place(at(1900, 200), 300, 400, WORK).0, 1620);
        // 左に別の画面がある並び(負の座標)
        let left_monitor = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        assert_eq!(place(at(-2000, 100), 300, 400, left_monitor).0, -1920);
        // 上にも下にも入らない高さでは、画面の上端
        assert_eq!(place(at(100, 500), 300, 2000, WORK).1, 0);
        // 文字が画面の下にはみ出していても、窓は画面の中
        assert_eq!(place(at(100, 1100), 300, 400, WORK).1, 640);
    }
}
