//! 候補ウィンドウの、ページと位置の計算。OS の API を呼ばない(窓そのものは `candidate_window.rs`)。

use std::ops::Range;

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
