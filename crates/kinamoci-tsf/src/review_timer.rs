//! 送る前の誤変換の知らせの、「手が止まってから」を待つタイマー。
//!
//! アプリのスレッドのタイマー(窓なし)で待つ。キーが来たら止める。1 つのスレッドに 1 つだけ(新しく掛けると、前のは止まる)。
//! 時間が来たら、アプリのスレッドで `fire` を呼ぶ(TSF の編集は、アプリのスレッドからしか頼めないため)。

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::com::guarded;
use crate::log::log;

struct Armed {
    timer: usize,
    fire: Box<dyn FnOnce()>,
}

thread_local! {
    /// このスレッドで、待っているもの
    static ARMED: RefCell<Option<Armed>> = const { RefCell::new(None) };
}

/// `delay_ms` ミリ秒たったら `fire` を呼ぶ。前に掛けたものは止める。掛けられなければ `false`。
pub fn arm(delay_ms: u32, fire: impl FnOnce() + 'static) -> bool {
    disarm();
    // SAFETY: 窓のないタイマー。`tick` は、DLL の中の関数。DLL は、TextService が生きている間は外されず、
    // TextService は `Deactivate` で `disarm` する
    let timer = unsafe { SetTimer(None, 0, delay_ms, Some(tick)) };
    if timer == 0 {
        log!("could not set the review timer");
        return false;
    }
    let armed = Armed {
        timer,
        fire: Box::new(fire),
    };
    let stored = ARMED.try_with(|slot| {
        slot.try_borrow_mut()
            .map(|mut slot| *slot = Some(armed))
            .is_ok()
    });
    if stored != Ok(true) {
        // SAFETY: このスレッドで `SetTimer` が返した番号
        let _ = unsafe { KillTimer(None, timer) };
        return false;
    }
    true
}

/// 待っているものを止める(なければ、何もしない)。`fire` は呼ばずに捨てる。
pub fn disarm() {
    drop(take(None));
}

/// 待っているものを外して、タイマーを止める。`timer` を指すときは、その番号のときだけ。
fn take(timer: Option<usize>) -> Option<Armed> {
    let armed = ARMED
        .try_with(|slot| {
            let mut slot = slot.try_borrow_mut().ok()?;
            if timer.is_some_and(|t| slot.as_ref().is_none_or(|a| a.timer != t)) {
                return None;
            }
            slot.take()
        })
        .ok()
        .flatten()?;
    // SAFETY: このスレッドで `SetTimer` が返した番号
    let _ = unsafe { KillTimer(None, armed.timer) };
    Some(armed)
}

extern "system" fn tick(_hwnd: HWND, _message: u32, timer: usize, _time: u32) {
    let _ = guarded("the review timer", || {
        match take(Some(timer)) {
            // 借りていない状態で呼ぶ(`fire` の中で、また掛けてもよい)
            Some(armed) => (armed.fire)(),
            // もう止めたもの(遅れて来た知らせ)
            None => {
                // SAFETY: このスレッドで `SetTimer` が返した番号
                let _ = unsafe { KillTimer(None, timer) };
            }
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};

    /// `for_ms` ミリ秒の間、このスレッドのメッセージを回す。
    fn pump(for_ms: u64) {
        let end = Instant::now() + Duration::from_millis(for_ms);
        let mut msg = MSG::default();
        while Instant::now() < end {
            // SAFETY: `msg` は有効な書き込み先。このスレッドのメッセージだけを読む
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                // SAFETY: 読んだメッセージを、そのまま渡す
                unsafe { DispatchMessageW(&msg) };
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn fires_once_after_the_delay_unless_disarmed() {
        let fired = Rc::new(Cell::new(0));
        let count = Rc::clone(&fired);
        assert!(arm(20, move || count.set(count.get() + 1)));
        pump(150);
        assert_eq!(fired.get(), 1);
        // 止めたものは、呼ばない
        let count = Rc::clone(&fired);
        assert!(arm(20, move || count.set(count.get() + 1)));
        disarm();
        pump(100);
        assert_eq!(fired.get(), 1);
        // 掛け直すと、前のものは呼ばない
        let first = Rc::clone(&fired);
        assert!(arm(20, move || first.set(first.get() + 10)));
        let second = Rc::clone(&fired);
        assert!(arm(20, move || second.set(second.get() + 1)));
        pump(150);
        assert_eq!(fired.get(), 2);
    }

    /// 打鍵のたびに増える手間(タイマーを止めて、掛け直す)。測るだけなので、ふだんは動かさない。
    #[test]
    #[ignore]
    fn measure_arm_and_disarm() {
        let n = 20_000;
        let start = Instant::now();
        for _ in 0..n {
            arm(800, || {});
            disarm();
        }
        let each = start.elapsed() / n;
        println!("arm + disarm: {each:?} each");
    }
}
