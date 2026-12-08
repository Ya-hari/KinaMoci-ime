//! IME の確かめ用の小さい画面。gpui-component の入力欄で、日本語の変換ができるかを見る。
#![windows_subsystem = "windows"]

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::*;

struct Probe {
    reading: Entity<InputState>,
    word: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl Probe {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reading = cx.new(|cx| InputState::new(window, cx).placeholder("よみ"));
        let word = cx.new(|cx| InputState::new(window, cx).placeholder("単語"));
        let _subscriptions = [&reading, &word]
            .map(|state| cx.subscribe_in(state, window, |_, _, _: &InputEvent, _, cx| cx.notify()))
            .into();
        Self {
            reading,
            word,
            _subscriptions,
        }
    }
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reading = self.reading.read(cx).value();
        let word = self.word.read(cx).value();
        v_flex()
            .size_full()
            .p_5()
            .gap_3()
            .child("日本語を打って、変換できるかを確かめます。")
            .child(Input::new(&self.reading))
            .child(Input::new(&self.word))
            .child(format!("よみの値: {reading}"))
            .child(format!("単語の値: {word}"))
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(560.), px(360.)), cx)),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Probe::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
