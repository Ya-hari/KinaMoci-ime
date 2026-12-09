//! 設定の部品(スイッチ、ラジオ、選択肢の切り替え、色の丸、お知らせ)。形は、Slint 版の `ui/components/` と同じ。
//!
//! 操作を受ける部品は、`Option<Click>` を取る。`None` のときは、使えない見た目になる(押しても何も起きない)。

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme;

/// 押されたときの処理。`cx.listener(...)` で作る。
pub type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

const DISABLED_OPACITY: f32 = 0.45;

/// 36×20 のスイッチ。
pub fn switch(id: impl Into<ElementId>, checked: bool, on: Option<Click>) -> AnyElement {
    let enabled = on.is_some();
    div()
        .id(id)
        .flex_none()
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .rounded(px(10.))
        .flex()
        .items_center()
        .bg(if checked {
            theme::accent()
        } else {
            theme::control_off()
        })
        .when(checked, |track| track.justify_end())
        .child(div().size(px(16.)).rounded(px(8.)).bg(theme::on_accent()))
        .when(!enabled, |track| track.opacity(DISABLED_OPACITY))
        .when_some(on, |track, on| {
            track
                .cursor_pointer()
                .on_click(move |e, w, cx| on(e, w, cx))
        })
        .into_any_element()
}

/// ラジオボタン(丸と名前)。
pub fn radio(
    id: impl Into<ElementId>,
    label: &'static str,
    checked: bool,
    on: Option<Click>,
) -> AnyElement {
    h_flex()
        .id(id)
        .gap(px(6.))
        .when(on.is_none(), |row| row.opacity(DISABLED_OPACITY))
        .when_some(on, |row, on| {
            row.cursor_pointer().on_click(move |e, w, cx| on(e, w, cx))
        })
        .child(
            div()
                .flex_none()
                .size(px(16.))
                .rounded(px(8.))
                .border_1()
                .border_color(if checked {
                    theme::accent()
                } else {
                    theme::control_border()
                })
                .flex()
                .items_center()
                .justify_center()
                .when(checked, |ring| {
                    ring.child(div().size(px(8.)).rounded(px(4.)).bg(theme::accent()))
                }),
        )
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
        .gap(px(2.))
        .rounded(px(7.))
        .bg(theme::field())
        .children(items.into_iter().enumerate().map(|(i, (label, on))| {
            let selected = i == current;
            let enabled = on.is_some();
            div()
                .id((id, i))
                .h_full()
                .px(px(12.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .when(selected, |item| {
                    item.bg(theme::control_face())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent())
                })
                .when(!enabled, |item| item.opacity(DISABLED_OPACITY))
                .when_some(on, |item, on| {
                    item.cursor_pointer().on_click(move |e, w, cx| on(e, w, cx))
                })
                .child(label)
        }))
        .into_any_element()
}

/// アクセントの色の丸。選んでいるものは、チェックを付ける。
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
        .border_2()
        .border_color(if selected {
            theme::text()
        } else {
            theme::field()
        })
        .text_size(px(12.))
        .text_color(theme::on_accent())
        .when(selected, |dot| dot.child("✓"))
        .when_some(on, |dot, on| {
            dot.cursor_pointer().on_click(move |e, w, cx| on(e, w, cx))
        })
        .into_any_element()
}

/// 動かせない、スライダーの見た目(まだ使えない設定の仮の表示)。
pub fn static_slider(value: f32, minimum: f32, maximum: f32) -> AnyElement {
    let ratio = ((value - minimum) / (maximum - minimum)).clamp(0., 1.);
    let width = 180.;
    div()
        .flex_none()
        .w(px(width))
        .h(px(22.))
        .relative()
        .opacity(DISABLED_OPACITY)
        .child(
            div()
                .absolute()
                .top(px(9.))
                .w_full()
                .h(px(4.))
                .rounded(px(2.))
                .bg(theme::control_off()),
        )
        .child(
            div()
                .absolute()
                .top(px(9.))
                .w(px(width * ratio))
                .h(px(4.))
                .rounded(px(2.))
                .bg(theme::accent()),
        )
        .child(
            div()
                .absolute()
                .top(px(3.))
                .left(px((width - 16.) * ratio))
                .size(px(16.))
                .rounded(px(8.))
                .bg(theme::accent()),
        )
        .into_any_element()
}

/// 「まだ使えません」などの、お知らせの帯。
pub fn notice(text: impl Into<SharedString>) -> AnyElement {
    div()
        .my(px(4.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(6.))
        .bg(theme::field())
        .text_size(px(12.))
        .text_color(theme::text_sub())
        .child(text.into())
        .into_any_element()
}

/// 入力欄の見た目だけの、使えない検索欄。
pub fn disabled_search(text: &'static str) -> AnyElement {
    h_flex()
        .flex_none()
        .w(px(220.))
        .h(px(30.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(theme::field())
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
