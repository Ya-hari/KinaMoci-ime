//! ユーザー辞書の「単語を登録する」窓(`--add-word`)。設定の画面は出さない、小さな窓。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kinamoci_ipc::settings::{self, Theme};

use crate::add_word::{self, PARTS, Request};
use crate::theme;

/// 窓を出して、閉じられるまで動かす。
pub fn run(request: Request) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::apply(cx);
            let options = theme::window_options(
                "単語を登録",
                size(px(440.), px(330.)),
                size(px(380.), px(310.)),
                cx,
            );
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| AddWordView::new(&request, window, cx))
            })
            .detach_and_log_err(cx);
        });
}

struct AddWordView {
    reading: Entity<InputState>,
    surface: Entity<InputState>,
    part: usize,
    /// 画面の下に出す一言(登録できなかった理由など)
    message: Option<&'static str>,
}

impl AddWordView {
    fn new(request: &Request, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // 配色は、設定のとおり(読めなければ、ライト)
        let loaded = settings::default_path().map(|path| settings::load(&path).settings);
        let appearance = loaded.map(|s| s.appearance).unwrap_or_default();
        let dark = match appearance.theme {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        theme::set(dark, &appearance.accent, cx);

        let reading = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例: きなこ")
                .default_value(request.reading.clone())
        });
        let surface = cx.new(|cx| InputState::new(window, cx).placeholder("例: 黄粉"));
        // 読みが入っているときは、表記から。なければ、読みから打ち始める
        let first = if request.reading.is_empty() {
            &reading
        } else {
            &surface
        };
        first.update(cx, |state, cx| state.focus(window, cx));

        // Enter で登録する(変換の途中の Enter は、入力欄が確定に使うので、ここには来ない想定。実機では未確認)
        for input in [&reading, &surface] {
            cx.subscribe_in(input, window, |view, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.register(window, cx);
                }
            })
            .detach();
        }
        Self {
            reading,
            surface,
            part: 0,
            message: None,
        }
    }

    fn register(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let reading = self.reading.read(cx).value();
        let surface = self.surface.read(cx).value();
        let result =
            add_word::check(&reading, &surface, self.part).and_then(|word| add_word::submit(&word));
        self.message = result.err();
        cx.notify();
    }

    fn labelled(label: &'static str, input: &Entity<InputState>) -> impl IntoElement {
        v_flex()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_sub())
                    .child(label),
            )
            .child(Input::new(input))
    }
}

impl Render for AddWordView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chips = PARTS.iter().enumerate().map(|(i, name)| {
            let selected = i == self.part;
            div()
                .id(("part", i))
                .h(px(26.))
                .px(px(10.))
                .rounded(px(13.))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(12.))
                .border_1()
                .border_color(if selected {
                    theme::accent()
                } else {
                    theme::border()
                })
                .when(selected, |chip| {
                    chip.bg(theme::accent()).text_color(theme::on_accent())
                })
                .child(*name)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.part = i;
                    cx.notify();
                }))
        });
        v_flex()
            .size_full()
            .p(px(20.))
            .gap(px(14.))
            .bg(theme::main())
            .text_color(theme::text())
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("単語を登録する"),
            )
            .child(Self::labelled("読み", &self.reading))
            .child(Self::labelled("表記", &self.surface))
            .child(
                v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_sub())
                            .child("品詞"),
                    )
                    .child(h_flex().flex_wrap().gap(px(6.)).children(chips)),
            )
            .child(
                div()
                    .h(px(18.))
                    .text_size(px(12.))
                    .text_color(theme::bad())
                    .children(self.message),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        Button::new("cancel")
                            .label("キャンセル")
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .child(
                        Button::new("register")
                            .label("登録")
                            .primary()
                            .on_click(cx.listener(|view, _, window, cx| view.register(window, cx))),
                    ),
            )
    }
}
