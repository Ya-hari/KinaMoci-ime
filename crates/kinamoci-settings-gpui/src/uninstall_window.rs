//! 解除の画面。上に今の段階、進み具合、下に記録の欄。中身は `uninstall::Screen`。
//!
//! 解除(スクリプト)は別のスレッドで動かし、画面ができてから始める。画面を作れない・途中で落ちるときも、
//! 解除は最後まで行って、結果をメッセージで出す。

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::theme;
use crate::trace;
use crate::uninstall::{self, Kind, Screen, UI_TIMEOUT};

enum Message {
    Line(String),
    Finished(String, Kind),
}

/// 画面とスレッドで共有する印。
#[derive(Default)]
struct Flags {
    /// 解除が終わった(画面を閉じてよい)
    finished: AtomicBool,
    /// 画面が結果を受け取った
    received: AtomicBool,
}

/// 解除のスレッド。返すのは、結果の文と種類。
type Worker = JoinHandle<(String, Kind)>;

/// 解除して、終了コードを返す。
pub fn run(root: PathBuf, english: bool) -> i32 {
    let flags = Arc::new(Flags::default());
    let worker: Rc<RefCell<Option<Worker>>> = Rc::default();
    // GPUI は、画面を作れないと panic することがある。そのときも、解除はする
    let shown = catch_unwind(AssertUnwindSafe(|| {
        show_window(&root, english, &flags, &worker)
    }));
    trace::log(format!(
        "window: the app loop ended (panicked={}) worker_started={}",
        shown.is_err(),
        worker.borrow().is_some()
    ));
    let worker = worker.borrow_mut().take();
    let (text, kind) = match worker {
        Some(worker) => match worker.join() {
            Ok(result) => result,
            Err(_) => return 1,
        },
        // 画面が出せなかったので、まだ始めていない
        None => uninstall::uninstall(&root, english, |_| {}),
    };
    let received = flags.received.load(Ordering::SeqCst);
    trace::log(format!(
        "window: finishing received={received} kind={kind:?}"
    ));
    if !received {
        uninstall::show(&text, kind);
    }
    i32::from(kind == Kind::Failed)
}

fn show_window(
    root: &Path,
    english: bool,
    flags: &Arc<Flags>,
    worker: &Rc<RefCell<Option<Worker>>>,
) {
    let (root, flags, worker) = (root.to_owned(), Arc::clone(flags), Rc::clone(worker));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::apply(cx);
            let options = theme::window_options(
                "KinaMoci",
                size(px(560.), px(400.)),
                size(px(420.), px(300.)),
                cx,
            );
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                // 解除が終わるまで、閉じられない
                let closable = Arc::clone(&flags);
                window.on_window_should_close(cx, move |_, _| {
                    let allowed = closable.finished.load(Ordering::SeqCst);
                    trace::log(format!("ui: close requested allowed={allowed}"));
                    allowed
                });
                let (sender, receiver) = mpsc::unbounded();
                *worker.borrow_mut() = Some(start(root, english, Arc::clone(&flags), sender));
                cx.new(|cx| UninstallView::new(english, flags, receiver, cx))
            });
            cx.spawn(async move |cx| {
                if opened.await.is_err() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

fn start(
    root: PathBuf,
    english: bool,
    flags: Arc<Flags>,
    sender: mpsc::UnboundedSender<Message>,
) -> Worker {
    std::thread::spawn(move || {
        let (text, kind) = uninstall::uninstall(&root, english, |line| {
            let _ = sender.unbounded_send(Message::Line(line.to_owned()));
        });
        trace::log(format!("worker: the script ended kind={kind:?}"));
        flags.finished.store(true, Ordering::SeqCst);
        if sender
            .unbounded_send(Message::Finished(text.clone(), kind))
            .is_ok()
        {
            let deadline = Instant::now() + UI_TIMEOUT;
            while !flags.received.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            trace::log(format!(
                "worker: waited for the screen received={}",
                flags.received.load(Ordering::SeqCst)
            ));
            if !flags.received.load(Ordering::SeqCst) {
                // 画面が固まっている。結果はメッセージで出して、終える(閉じられない画面を残さない)
                uninstall::show(&text, kind);
                std::process::exit(i32::from(kind == Kind::Failed));
            }
        }
        (text, kind)
    })
}

struct UninstallView {
    screen: Screen,
    scroll: ScrollHandle,
}

impl UninstallView {
    fn new(
        english: bool,
        flags: Arc<Flags>,
        mut messages: UnboundedReceiver<Message>,
        cx: &mut Context<Self>,
    ) -> Self {
        if trace::enabled() {
            // 画面のスレッドが動いているかを、1 秒ごとに記録する(止まったら、記録も止まる)
            cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    trace::log("ui: tick");
                }
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            while let Some(message) = messages.next().await {
                let updated = this.update(cx, |view, cx| {
                    match message {
                        Message::Line(line) => {
                            trace::log("ui: got a line");
                            view.screen.apply(&line);
                        }
                        Message::Finished(text, kind) => {
                            trace::log("ui: got the result");
                            view.screen.finish(&text, kind);
                            flags.received.store(true, Ordering::SeqCst);
                        }
                    }
                    // 新しい行が見えるように、いちばん下まで送る
                    view.scroll.scroll_to_bottom();
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            screen: Screen::new(english),
            scroll: ScrollHandle::new(),
        }
    }
}

impl Render for UninstallView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let close = if self.screen.english {
            "Close"
        } else {
            "閉じる"
        };
        v_flex()
            .size_full()
            .p(px(16.))
            .gap(px(10.))
            .bg(theme::main())
            .text_color(theme::text())
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.screen.headline.clone()),
            )
            .child(Progress::new("progress").value(self.screen.progress * 100.))
            .child(
                div()
                    .id("log")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .border_1()
                    .border_color(theme::border())
                    .rounded(px(6.))
                    .bg(theme::control_face())
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .children(
                        self.screen
                            .lines
                            .iter()
                            .map(|line| div().child(line.clone())),
                    ),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("close")
                        .primary()
                        .label(close)
                        .disabled(!self.screen.finished)
                        .on_click(|_, _, cx| cx.quit()),
                ),
            )
    }
}
