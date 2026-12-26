//! 候補ウィンドウの、なめらかな動きの計算。OS の API を呼ばない(タイマーと描画は `candidate_window.rs`)。
//!
//! 動きは 2 つ。窓を出すときに、うっすら現れる(フェード)のと、選んでいる行の帯が、次の行へ滑るの。
//! **打つ手を待たせない。** 最初の 1 枚は、キーを押したときにすぐ出す。続きは、画面の書き換えに合わせて描く
//! (`candidate_window.rs` の `Ticker`)。途中で次のキーが来たら、帯は、そのとき見えている所から、次の行へ向かう。

use std::time::Duration;

use crate::candidate_paint::IRect;

/// 窓が現れるまでの時間。
pub const FADE: Duration = Duration::from_millis(150);
/// 帯が、次の行へ着くまでの時間。
pub const SLIDE: Duration = Duration::from_millis(130);
/// 1 枚目に見せる、進み具合の分(画面の書き換え 1 回分)。0 から始めると、キーを押しても、何も変わらない 1 枚が入る。
const HEAD_START: Duration = Duration::from_millis(10);

/// 始めてから `elapsed` たったときの、進み具合(0〜1)。初めが速く、終わりはゆっくり。
pub fn progress(elapsed: Duration, total: Duration) -> f32 {
    let t = ((elapsed + HEAD_START).as_secs_f32() / total.as_secs_f32()).min(1.0);
    1.0 - (1.0 - t).powi(2)
}

/// 進み具合 `at` のときの、窓全体の不透明度。
pub fn opacity(at: f32) -> u8 {
    (at.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 進み具合 `at` のときの、帯の場所。
pub fn band(from: IRect, to: IRect, at: f32) -> IRect {
    let mix = |a: i32, b: i32| a + ((b - a) as f32 * at.clamp(0.0, 1.0)).round() as i32;
    IRect {
        x: mix(from.x, to.x),
        y: mix(from.y, to.y),
        w: mix(from.w, to.w),
        h: mix(from.h, to.h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_motion_starts_moving_at_once_and_ends_on_time() {
        // 1 枚目から進んでいる。ただし、一度に大きくは跳ばない
        assert!((0.1..0.2).contains(&progress(Duration::ZERO, FADE)));
        assert!((0.1..0.2).contains(&progress(Duration::ZERO, SLIDE)));
        assert_eq!(progress(FADE, FADE), 1.0);
        assert_eq!(progress(Duration::from_secs(5), SLIDE), 1.0);
        // 戻らない
        let steps: Vec<f32> = (0..=15)
            .map(|i| progress(Duration::from_millis(i * 10), FADE))
            .collect();
        assert!(
            steps.windows(2).all(|w| w[0] <= w[1] && w[1] - w[0] < 0.15),
            "{steps:?}"
        );
    }

    #[test]
    fn the_band_goes_from_one_row_to_the_other() {
        let row = |y: i32| IRect {
            x: 5,
            y,
            w: 100,
            h: 20,
        };
        assert_eq!(band(row(0), row(40), 0.0), row(0));
        assert_eq!(band(row(0), row(40), 0.5), row(20));
        assert_eq!(band(row(0), row(40), 1.0), row(40));
        // 上へも動く。範囲の外の進み具合は、収める
        assert_eq!(band(row(40), row(0), 2.0), row(0));
        assert_eq!((opacity(0.0), opacity(1.0), opacity(3.0)), (0, 255, 255));
    }
}
