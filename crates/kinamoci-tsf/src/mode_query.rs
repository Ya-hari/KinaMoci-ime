//! 使い始めの入力モードを、アプリを待たせずにサーバーに聞く。
//!
//! 聞くのは別のスレッドで、答えは、アプリのスレッドのタイマーで受け取る(TSF とタスクバーの表示は、アプリのスレッドからしか
//! 触れないため)。サーバーが固まっていても、`Activate` は止まらない。
//!
//! 別のスレッドが DLL のコードを実行している間に、DLL が外されると、アプリが落ちる。そのため、スレッドを作る前に、
//! DLL をこのプロセスに留める(プロセスが終わるまで、外されない)。

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::PCWSTR;

use crate::backend::Asked;
use crate::com::guarded;
use crate::log::log;

/// 答えが来たかを見る間隔(ミリ秒)。
const TICK_MS: u32 = 30;
/// この回数見ても来なければ、あきらめる(約 3 秒。聞く側の時間切れより、長い)。
const MAX_TICKS: u32 = 100;

struct Pending {
    timer: usize,
    answer: Receiver<Option<Asked>>,
    ticks: u32,
    apply: Box<dyn FnOnce(Asked)>,
}

thread_local! {
    /// このスレッドで、答えを待っているもの
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

/// 聞いている途中のもの。捨てると、答えを受け取らない。作ったスレッドで捨てる。
pub struct ModeQuery {
    timer: usize,
}

impl Drop for ModeQuery {
    fn drop(&mut self) {
        drop(take(self.timer));
    }
}

/// 待っているものを外して、タイマーを止める。もう外れていれば、何もしない(同じ番号のタイマーは、他人のもの)。
fn take(timer: usize) -> Option<Pending> {
    let pending = PENDING
        .try_with(|list| {
            let mut list = list.try_borrow_mut().ok()?;
            let at = list.iter().position(|p| p.timer == timer)?;
            Some(list.remove(at))
        })
        .ok()
        .flatten();
    if pending.is_some() {
        // SAFETY: このスレッドで `SetTimer` が返した番号
        let _ = unsafe { KillTimer(None, timer) };
    }
    pending
}

/// DLL を、プロセスが終わるまで外されないようにする。
pub fn pin_module() -> bool {
    let mut module = HMODULE::default();
    let inside: fn() -> bool = pin_module;
    // SAFETY: `FROM_ADDRESS` では、名前の代わりに、モジュールの中のアドレスを渡す。`module` は有効な書き込み先
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(inside as *const u16),
            &mut module,
        )
    }
    .is_ok()
}

/// `ask` を別のスレッドで呼び、答えがあれば、このスレッドで `apply` に渡す。始められなければ `None`。
pub fn start(
    ask: impl FnOnce() -> Option<Asked> + Send + 'static,
    apply: impl FnOnce(Asked) + 'static,
) -> Option<ModeQuery> {
    if !pin_module() {
        log!("not asking for the mode: cannot keep the DLL loaded");
        return None;
    }
    let (sender, answer) = channel();
    let spawned = std::thread::Builder::new()
        .name("kinamoci-mode".to_string())
        .spawn(move || {
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask));
            // 受け取る側が、もうなくてもよい
            let _ = sender.send(answer.ok().flatten());
        });
    if let Err(e) = spawned {
        log!("not asking for the mode: {e}");
        return None;
    }
    // SAFETY: 窓のないタイマー。`tick` は、DLL の中の関数(DLL は、上で留めた)
    let timer = unsafe { SetTimer(None, 0, TICK_MS, Some(tick)) };
    if timer == 0 {
        log!("not asking for the mode: cannot set a timer");
        return None;
    }
    PENDING.with(|list| {
        list.borrow_mut().push(Pending {
            timer,
            answer,
            ticks: 0,
            apply: Box::new(apply),
        });
    });
    Some(ModeQuery { timer })
}

/// 答えが来ていたら渡して、終わる。
fn poll(timer: usize) {
    let done = PENDING.with(|list| {
        let mut list = list.try_borrow_mut().ok()?;
        let pending = list.iter_mut().find(|p| p.timer == timer)?;
        match pending.answer.try_recv() {
            Ok(mode) => Some(mode),
            Err(TryRecvError::Disconnected) => Some(None),
            Err(TryRecvError::Empty) => {
                pending.ticks += 1;
                (pending.ticks >= MAX_TICKS).then_some(None)
            }
        }
    });
    let Some(mode) = done else {
        return;
    };
    // `apply` は、何も借りていない状態で呼ぶ(呼び戻されることがある)
    if let (Some(pending), Some(mode)) = (take(timer), mode) {
        (pending.apply)(mode);
    }
}

unsafe extern "system" fn tick(_hwnd: HWND, _message: u32, timer: usize, _time: u32) {
    let _ = guarded("the mode query", || {
        poll(timer);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};

    use kinamoci_core::session::Mode;

    use super::*;

    /// `done` になるか、`limit` が過ぎるまで、このスレッドのメッセージを処理する。
    fn pump(limit: Duration, done: impl Fn() -> bool) {
        let started = Instant::now();
        let mut message = MSG::default();
        while !done() && started.elapsed() < limit {
            // SAFETY: `message` は有効な書き込み先
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                // SAFETY: 取り出したばかりのメッセージ
                unsafe { DispatchMessageW(&message) };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    const DIRECT: Asked = Asked {
        mode: Mode::Direct,
        voice_vk: Some(b'H'),
    };

    fn receiver() -> (Rc<Cell<Option<Asked>>>, impl FnOnce(Asked)) {
        let got = Rc::new(Cell::new(None));
        let to = Rc::clone(&got);
        (got, move |mode| to.set(Some(mode)))
    }

    #[test]
    fn starting_does_not_wait_and_the_answer_arrives_on_this_thread() {
        let (release, wait) = mpsc::channel::<()>();
        let (got, apply) = receiver();
        let query = start(
            move || {
                wait.recv().ok()?;
                Some(DIRECT)
            },
            apply,
        );
        assert!(query.is_some());
        // 答えがまだでも、戻っている
        pump(Duration::from_millis(100), || false);
        assert_eq!(got.get(), None);
        release.send(()).unwrap();
        pump(Duration::from_secs(5), || got.get().is_some());
        assert_eq!(got.get(), Some(DIRECT));
    }

    #[test]
    fn a_dropped_query_never_applies() {
        let (got, apply) = receiver();
        let query = start(|| Some(DIRECT), apply);
        drop(query);
        pump(Duration::from_millis(200), || false);
        assert_eq!(got.get(), None);
    }
}
