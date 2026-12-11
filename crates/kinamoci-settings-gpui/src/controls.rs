//! 設定の部品(スイッチ、ラジオ、選択肢の切り替え、色の丸、お知らせ)。形は、Slint 版の `ui/components/` と同じ。
//!
//! 操作を受ける部品は、`Option<Click>` を取る。`None` のときは、使えない見た目になる(押しても何も起きない)。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme;

/// 押されたときの処理。`cx.listener(...)` で作る。
pub type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

const DISABLED_OPACITY: f32 = 0.45;

/// 36×20 のスイッチ(つまみは 14px、まわりに 3px)。
pub fn switch(id: impl Into<ElementId>, checked: bool, on: Option<Click>) -> AnyElement {
    let enabled = on.is_some();
    div()
        .id(id)
        .flex_none()
        .w(px(36.))
        .h(px(20.))
        .p(px(3.))
        .rounded(px(10.))
        .flex()
        .items_center()
        .bg(if checked {
            theme::accent()
        } else {
            theme::control_off()
        })
        .when(checked, |track| track.justify_end())
        .child(div().size(px(14.)).rounded(px(7.)).bg(theme::on_accent()))
        .when(!enabled, |track| track.opacity(DISABLED_OPACITY))
        .when_some(on, |track, on| {
            track
                .cursor_pointer()
                .on_click(move |e, w, cx| on(e, w, cx))
        })
        .into_any_element()
}

/// ラジオボタン(16px の丸と名前。選ばれているものは、太い輪)。
pub fn radio(
    id: impl Into<ElementId>,
    label: &'static str,
    checked: bool,
    on: Option<Click>,
) -> AnyElement {
    let mark = div().flex_none().size(px(16.)).rounded(px(8.));
    let mark = if checked {
        // 輪の太さ 5px、中は面の色
        mark.bg(theme::accent())
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(6.)).rounded(px(3.)).bg(theme::control_face()))
    } else {
        mark.bg(theme::control_face())
            .border_1()
            .border_color(theme::control_border())
    };
    h_flex()
        .id(id)
        .h(px(28.))
        .gap(px(6.))
        .when(on.is_none(), |row| row.opacity(DISABLED_OPACITY))
        .when_some(on, |row, on| {
            row.cursor_pointer().on_click(move |e, w, cx| on(e, w, cx))
        })
        .child(mark)
        .child(label)
        .into_any_element()
}

/// 選択肢を横に並べた切り替え。`items` は、(名前, 選んだときの処理)。
pub fn segmented(
    id: &'static str,
    items: Vec<(&'static str, Option<Click>)>,
    current: usize,
) -> AnyElement {
    h_flex()
        .flex_none()
        .h(px(28.))
        .p(px(2.))
        .rounded(px(6.))
        .bg(theme::field())
        .when(items.iter().all(|(_, on)| on.is_none()), |bar| {
            bar.opacity(DISABLED_OPACITY)
        })
        .children(items.into_iter().enumerate().map(|(i, (label, on))| {
            let selected = i == current;
            div()
                .id((id, i))
                .h_full()
                .px(px(12.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .when(selected, |item| {
                    item.bg(theme::control_face())
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when_some(on, |item, on| {
                    item.cursor_pointer().on_click(move |e, w, cx| on(e, w, cx))
                })
                .child(label)
        }))
        .into_any_element()
}

/// アクセントの色の丸(22px)。選んでいるものは、白いチェックを付ける。
pub fn color_dot(
    id: impl Into<ElementId>,
    color: Hsla,
    selected: bool,
    on: Option<Click>,
) -> AnyElement {
    div()
        .id(id)
        .flex_none()
        .size(px(22.))
        .rounded(px(11.))
        .bg(color)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::on_accent())
        .when(selected, |dot| dot.child("✓"))
        .when_some(on, |dot, on| {
            dot.cursor_pointer().on_click(move |e, w, cx| on(e, w, cx))
        })
        .into_any_element()
}

const SLIDER_WIDTH: f32 = 180.;
const SLIDER_TRACK: f32 = SLIDER_WIDTH - 16.;

/// スライダーを動かしたときの処理(新しい値を受ける)。
pub type Change = Box<dyn Fn(&i32, &mut Window, &mut App) + 'static>;

/// 180×22 のスライダーの見た目(溝 4px、つまみ 16px)。
fn slider_face(value: i32, minimum: i32, maximum: i32) -> Div {
    let ratio = ((value - minimum) as f32 / (maximum - minimum) as f32).clamp(0., 1.);
    let knob = SLIDER_TRACK * ratio;
    div()
        .flex_none()
        .w(px(SLIDER_WIDTH))
        .h(px(22.))
        .relative()
        .child(
            div()
                .absolute()
                .left(px(8.))
                .top(px(9.))
                .w(px(SLIDER_TRACK))
                .h(px(4.))
                .rounded(px(2.))
                .bg(theme::control_off()),
        )
        .child(
            div()
                .absolute()
                .left(px(8.))
                .top(px(9.))
                .w(px(knob))
                .h(px(4.))
                .rounded(px(2.))
                .bg(theme::accent()),
        )
        .child(
            div()
                .absolute()
                .left(px(knob))
                .top(px(3.))
                .size(px(16.))
                .rounded(px(8.))
                .bg(theme::control_face())
                .border_2()
                .border_color(theme::accent()),
        )
}

/// 動かせない、スライダーの見た目(まだ使えない設定の仮の表示)。
pub fn static_slider(value: i32, minimum: i32, maximum: i32) -> AnyElement {
    slider_face(value, minimum, maximum)
        .opacity(DISABLED_OPACITY)
        .into_any_element()
}

/// 押したところ・つまんで動かしたところの横の位置から、整数の値を決める。
pub fn slider_value(x: f32, minimum: i32, maximum: i32) -> i32 {
    let v = ((x - 8.) / SLIDER_TRACK * (maximum - minimum) as f32).round() as i32 + minimum;
    v.clamp(minimum, maximum)
}

/// 動かせるスライダー。`bounds` には、描かれた場所が入る(押した位置を、スライダーの中の位置にするため)。
/// つまんだまま、スライダーの外に出ると、そこから先は追わない。
pub fn slider(
    id: impl Into<ElementId>,
    value: i32,
    minimum: i32,
    maximum: i32,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    on_change: Change,
) -> AnyElement {
    let on_change = Rc::new(on_change);
    let at = {
        let bounds = bounds.clone();
        move |position: Point<Pixels>| {
            let x: f32 = (position.x - bounds.get().origin.x).into();
            slider_value(x, minimum, maximum)
        }
    };
    let (down, drag) = (on_change.clone(), on_change);
    let (at_down, at_drag) = (at.clone(), at);
    slider_face(value, minimum, maximum)
        .id(id)
        .cursor_pointer()
        .child(
            canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .on_mouse_down(MouseButton::Left, move |e, w, cx| {
            down(&at_down(e.position), w, cx)
        })
        .on_mouse_move(move |e, w, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                drag(&at_drag(e.position), w, cx)
            }
        })
        .into_any_element()
}

/// ボタン(高さ 30px、文字 13px)。`on` が `None` のときは、使えない見た目。`primary` は、強調の色。
pub fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    on: Option<Click>,
) -> AnyElement {
    let enabled = on.is_some();
    div()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .text_size(px(13.))
        .when(primary, |b| {
            b.bg(theme::accent()).text_color(theme::on_accent())
        })
        .when(!primary, |b| b.bg(theme::field()))
        .when(!enabled, |b| b.opacity(DISABLED_OPACITY))
        .when_some(on, |b, on| {
            b.cursor_pointer()
                .hover(move |h| {
                    if primary {
                        h.bg(theme::accent_pressed())
                    } else {
                        h.bg(theme::field_hover())
                    }
                })
                .on_click(move |e, w, cx| on(e, w, cx))
        })
        .child(label)
        .into_any_element()
}

/// 「まだ使えません」などの、お知らせの帯(高さ 36px)。
pub fn notice(text: impl Into<SharedString>) -> AnyElement {
    h_flex()
        .min_h(px(36.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(theme::field())
        .text_size(px(12.))
        .text_color(theme::text_sub())
        .child(text.into())
        .into_any_element()
}

/// 入力欄の見た目だけの、使えない検索欄(240×30)。
pub fn disabled_search(text: &'static str) -> AnyElement {
    h_flex()
        .flex_none()
        .w(px(240.))
        .h(px(30.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(theme::field())
        .opacity(0.6)
        .text_size(px(13.))
        .text_color(theme::text_hint())
        .child(text)
        .into_any_element()
}

/// 縦に積む、小さな値の組(右側の値と単位など)。
pub fn value_text(text: impl Into<SharedString>) -> AnyElement {
    v_flex()
        .justify_center()
        .text_size(px(13.))
        .text_color(theme::text_sub())
        .child(text.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::slider_value;

    #[test]
    fn the_slider_value_follows_the_position() {
        // 溝は x = 8 から 172 まで
        assert_eq!(slider_value(8., 0, 16), 0);
        assert_eq!(slider_value(90., 0, 16), 8);
        assert_eq!(slider_value(172., 0, 16), 16);
        assert_eq!(slider_value(-30., 12, 22), 12);
        assert_eq!(slider_value(400., 12, 22), 22);
    }
}
