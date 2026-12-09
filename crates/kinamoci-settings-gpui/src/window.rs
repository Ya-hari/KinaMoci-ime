//! 設定の画面。左にページの一覧、右にページ、下にステータスバー。
//!
//! 画面のスレッドでは、パイプは触らない(`worker.rs` のスレッドから、状態を受け取る)。

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kinamoci_ipc::settings;

use crate::open::{self, Page};
use crate::theme;
use crate::worker::{self, Command, Event, StatusView, Worker};

/// サーバーにつなぐ(挨拶まで)。
#[cfg(windows)]
fn connect() -> Result<
    kinamoci_ipc::client::ControlClient<kinamoci_ipc::pipe_stream::PipeStream>,
    kinamoci_ipc::client::ClientError,
> {
    let mut client = kinamoci_ipc::client::ControlClient::connect()
        .map_err(kinamoci_ipc::client::ClientError::Io)?;
    client.hello("kinamoci-settings", env!("CARGO_PKG_VERSION"))?;
    Ok(client)
}

/// Windows 以外には、管理用パイプがない(いつも、サーバーは停止中)。
#[cfg(not(windows))]
fn connect() -> Result<
    kinamoci_ipc::client::ControlClient<std::io::Cursor<Vec<u8>>>,
    kinamoci_ipc::client::ClientError,
> {
    Err(kinamoci_ipc::client::ClientError::Io(std::io::Error::from(
        std::io::ErrorKind::Unsupported,
    )))
}

/// 画面を出して、閉じられるまで動かす。
pub fn run(page: Page) {
    let path = settings::default_path();
    let (commands, receiver) = mpsc::channel();
    let (events, incoming) = futures::channel::mpsc::unbounded();
    let thread = {
        let path = path.clone();
        std::thread::Builder::new()
            .name("kinamoci-control".into())
            .spawn(move || {
                Worker::new(path, connect).run(receiver, move |event| {
                    let _ = events.unbounded_send(event);
                });
            })
            .expect("スレッドを作れる")
    };

    let for_view = commands.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::apply(cx);
            let options = theme::window_options(
                "KinaMoci の設定",
                size(px(1152.), px(712.)),
                size(px(900.), px(600.)),
                cx,
            );
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| SettingsView::new(page, path, for_view, incoming, window, cx))
            })
            .detach_and_log_err(cx);
        });

    // 溜まっている保存を済ませさせて、ワーカーを止める
    let _ = commands.send(Command::Quit);
    let _ = thread.join();
}

struct SettingsView {
    page: Page,
    status: StatusView,
    /// 操作の結果(ステータスバーの右)
    note: String,
    note_failed: bool,
    settings_path: Option<PathBuf>,
    recovery: Option<PathBuf>,
    /// 使い方の「打って試す」欄
    trial: Entity<TextareaState>,
    commands: Sender<Command>,
}

impl SettingsView {
    fn new(
        page: Page,
        settings_path: Option<PathBuf>,
        commands: Sender<Command>,
        mut events: UnboundedReceiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let updated = this.update(cx, |view, cx| {
                    view.receive(event);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        let path_text = settings_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let mut status = StatusView::stopped(&path_text);
        if let Some(path) = &settings_path {
            status.warnings = worker::format_warnings(&settings::load(path).warnings);
        }
        Self {
            page,
            status,
            note: String::new(),
            note_failed: false,
            settings_path,
            recovery: open::recovery_script(),
            trial: cx.new(|cx| TextareaState::new(window, cx).rows(4)),
            commands,
        }
    }

    fn receive(&mut self, event: Event) {
        match event {
            Event::Status(status) => self.status = status,
            Event::Saved(outcome) => {
                self.note = outcome.note;
                self.note_failed = outcome.failed;
                if let Some(warnings) = outcome.warnings {
                    self.status.warnings = warnings;
                }
            }
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w(px(210.))
            .flex_none()
            .px(px(8.))
            .gap(px(1.))
            .child(
                h_flex()
                    .h(px(48.))
                    .px(px(12.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("KinaMoci"),
            )
            .children(Page::ALL.map(|page| {
                let selected = page == self.page;
                h_flex()
                    .id(page.title())
                    .h(px(34.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |item| {
                        item.bg(theme::nav_selected())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent())
                    })
                    .when(!selected, |item| item.hover(|s| s.bg(theme::hover())))
                    .child(page.title())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page = page;
                        cx.notify();
                    }))
            }))
    }

    fn home(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = &self.status;
        let running = s.engine_kind != 0;
        let mut rows = vec![group("エンジン"), info("状態", s.engine_text.clone())];
        if running {
            rows.push(info("サーバーの版", s.server_version.clone()));
            rows.push(info("稼働時間", s.uptime.clone()));
        }
        rows.push(info("設定ファイル", s.settings_path.clone()));
        rows.push(row(
            "エンジンを再起動",
            "止めたあと、次のキー入力で起動し直す",
            Button::new("restart")
                .label("再起動")
                .disabled(!running)
                .on_click(cx.listener(|view, _, _, _| {
                    let _ = view.commands.send(Command::Restart);
                })),
        ));
        rows.push(group("辞書パック"));
        if s.dictionaries.is_empty() {
            let reason = if running {
                "ありません"
            } else {
                "サーバーが停止中のため、取得できません"
            };
            rows.push(info("読み込み中の辞書", reason));
        }
        for (id, name) in &s.dictionaries {
            rows.push(info(id.clone(), name.clone()));
        }
        rows.push(group("学習"));
        rows.push(info("学習した語", s.learned_words.clone()));
        if !s.warnings.is_empty() {
            rows.push(group("設定ファイルの警告"));
            for warning in &s.warnings {
                rows.push(note(warning.clone(), theme::caution()));
            }
        }
        rows
    }

    fn usage(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let recovery_sub = if self.recovery.is_some() {
            "状態を表示します。手順を選ぶまで、何も変えません"
        } else {
            "インストールした KinaMoci の設定画面から開けます"
        };
        vec![
            group("最初に"),
            note(
                "Win+Space(Windows キーを押しながら Space)を押して、「日本語 - KinaMoci」を選びます。",
                theme::text(),
            ),
            group("基本の操作"),
            keys("変換する・次の候補にする", "", &["Space"]),
            keys("確定する", "", &["Enter"]),
            keys(
                "移動する",
                "打っている途中はカーソル、変換中は文節",
                &["←", "→"],
            ),
            keys("変換中の文節を、短く・長くする", "", &["Shift + ← →"]),
            keys("候補を番号で選ぶ", "", &["1 〜 9"]),
            keys("ひらがなと英数を切り替える", "", &["半角/全角"]),
            group("困ったとき"),
            note(
                "うまく打てないときは、Win+Space で「Microsoft IME」に切り替えます。",
                theme::text(),
            ),
            row(
                "KinaMoci の復旧",
                recovery_sub,
                Button::new("recovery")
                    .label("開く")
                    .disabled(self.recovery.is_none())
                    .on_click(cx.listener(|view, _, _, _| {
                        if let Some(script) = &view.recovery {
                            open::run_like_a_double_click(script);
                        }
                    })),
            ),
            group("打って試す"),
            note(
                "例: kyouhaiitenkidesune と打って Space → ← → で文節を移動 → Space で別の候補 → Enter",
                theme::text(),
            ),
            div()
                .flex_none()
                .child(Textarea::new(&self.trial))
                .into_any_element(),
        ]
    }

    fn about(&self) -> Vec<AnyElement> {
        let settings_dir = self
            .settings_path
            .as_deref()
            .and_then(|p| p.parent())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let log_dir = std::env::var_os("LOCALAPPDATA")
            .map(|dir| {
                PathBuf::from(dir)
                    .join("KinaMoci")
                    .join("log")
                    .display()
                    .to_string()
            })
            .unwrap_or_default();
        vec![
            group("KinaMoci"),
            info("概要", "Windows 用の日本語入力(IME)"),
            info("版", concat!("v", env!("CARGO_PKG_VERSION"))),
            info("ライセンス", env!("CARGO_PKG_LICENSE")),
            info("設定フォルダ", settings_dir),
            info("ログフォルダ", log_dir),
            group("使っているもの"),
            info("GPUI", "この設定画面の土台(Apache-2.0)"),
            info("gpui-component", "この設定画面の部品(Apache-2.0)"),
            info("Mozc", "辞書の元データ(BSD-3-Clause ほか)"),
            info("SudachiDict", "辞書の元データ(Apache-2.0 ほか)"),
            info("Wikipedia 日本語版", "言語モデルの元データ(CC BY-SA 4.0)"),
            note(
                "それぞれの著作権表示と許諾の全文は、辞書パックに同梱しています。",
                theme::text_sub(),
            ),
        ]
    }

    fn status_bar(&self) -> impl IntoElement {
        let s = &self.status;
        let dot = match s.engine_kind {
            3 => theme::ok(),
            1 | 2 => theme::caution(),
            4 => theme::bad(),
            _ => theme::idle(),
        };
        let dictionaries = s
            .dictionaries
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        h_flex()
            .h(px(30.))
            .flex_none()
            .px(px(28.))
            .gap(px(14.))
            .text_size(px(12.))
            .text_color(theme::text_sub())
            .child(div().size(px(6.)).rounded(px(3.)).bg(dot))
            .child(s.engine_text.clone())
            .when(!dictionaries.is_empty(), |bar| {
                bar.child(format!("· 辞書: {dictionaries}"))
            })
            .child(div().flex_1())
            .child(
                div()
                    .when(self.note_failed, |note| note.text_color(theme::bad()))
                    .child(self.note.clone()),
            )
            .child(concat!("v", env!("CARGO_PKG_VERSION")))
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = match self.page {
            Page::Home => self.home(cx),
            Page::Usage => self.usage(cx),
            Page::About => self.about(),
        };
        h_flex()
            .size_full()
            .items_stretch()
            .bg(theme::sidebar())
            .text_color(theme::text())
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .mt(px(8.))
                    .bg(theme::main())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_tl(px(8.))
                    .child(
                        div()
                            .px(px(28.))
                            .pt(px(20.))
                            .pb(px(4.))
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.page.title()),
                    )
                    .child(
                        // ページごとの id にして、スクロールの位置を持ち越さない
                        div()
                            .id(self.page.title())
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(28.))
                            .pb(px(12.))
                            .children(rows),
                    )
                    .child(self.status_bar()),
            )
    }
}

/// まとまりの見出し。
fn group(text: &'static str) -> AnyElement {
    h_flex()
        .h(px(40.))
        .items_end()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::accent())
        .child(text)
        .into_any_element()
}

/// 名前と値を並べるだけの行(読み取り専用)。
fn info(label: impl Into<SharedString>, value: impl Into<SharedString>) -> AnyElement {
    h_flex()
        .h(px(34.))
        .px(px(10.))
        .gap(px(16.))
        .rounded(px(6.))
        .hover(|s| s.bg(theme::hover()))
        .child(
            div()
                .w(px(160.))
                .flex_none()
                .truncate()
                .text_color(theme::text_sub())
                .child(label.into()),
        )
        .child(div().flex_1().min_w_0().truncate().child(value.into()))
        .into_any_element()
}

/// 左に名前と説明、右に操作の部品。
fn row(label: &'static str, sub: &'static str, control: impl IntoElement) -> AnyElement {
    h_flex()
        .min_h(px(if sub.is_empty() { 34. } else { 52. }))
        .px(px(10.))
        .gap(px(10.))
        .rounded(px(6.))
        .hover(|s| s.bg(theme::hover()))
        .child(
            v_flex()
                .flex_1()
                .child(label)
                .when(!sub.is_empty(), |texts| {
                    texts.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_sub())
                            .child(sub),
                    )
                }),
        )
        .child(control)
        .into_any_element()
}

/// キーの表示がある行。
fn keys(label: &'static str, sub: &'static str, keys: &[&'static str]) -> AnyElement {
    row(
        label,
        sub,
        h_flex().gap(px(10.)).children(keys.iter().map(|key| {
            h_flex()
                .h(px(24.))
                .px(px(8.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::field())
                .text_size(px(12.))
                .child(*key)
        })),
    )
}

/// 折り返す、説明の文。
fn note(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .py(px(4.))
        .text_size(px(13.))
        .text_color(color)
        .child(text.into())
        .into_any_element()
}
