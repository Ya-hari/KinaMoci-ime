//! 送る前の誤変換の知らせの、「手が止まってから」を待つタイマー。
//!
//! アプリのスレッドのタイマー(窓なし)で待つ。キーが来たら止める。1 つのスレッドに、[`Use`] ごとに 1 つだけ
//! (新しく掛けると、同じ使い道の前のものは止まる)。
//! 時間が来たら、アプリのスレッドで `fire` を呼ぶ(TSF の編集は、アプリのスレッドからしか頼めないため)。

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::com::guarded;
use crate::log::log;

/// タイマーの使い道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// 送る前の誤変換の知らせ
    Review,
    /// 少し遅れて出る補正
    Correct,
    /// 音声入力の、ここまでの文
    Voice,
}

struct Armed {
    why: Use,
    timer: usize,
    fire: Box<dyn FnOnce()>,
}

thread_local! {
    /// このスレッドで、待っているもの
    static ARMED: RefCell<Vec<Armed>> = const { RefCell::new(Vec::new()) };
}

/// `delay_ms` ミリ秒たったら `fire` を呼ぶ。前に掛けたものは止める。掛けられなければ `false`。
pub fn arm(why: Use, delay_ms: u32, fire: impl FnOnce() + 'static) -> bool {
    disarm(why);
    // SAFETY: 窓のないタイマー。`tick` は、DLL の中の関数。DLL は、TextService が生きている間は外されず、
    // TextService は `Deactivate` で `disarm` する
    let timer = unsafe { SetTimer(None, 0, delay_ms, Some(tick)) };
    if timer == 0 {
        log!("could not set the review timer");
        return false;
    }
    let armed = Armed {
        why,
        timer,
        fire: Box::new(fire),
    };
    let stored = ARMED.try_with(|slot| {
        slot.try_borrow_mut()
            .map(|mut slot| slot.push(armed))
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
pub fn disarm(why: Use) {
    drop(take(|a| a.why == why));
}

/// `which` に合う、待っているものを外して、タイマーを止める。
fn take(which: impl Fn(&Armed) -> bool) -> Option<Armed> {
    let armed = ARMED
        .try_with(|slot| {
            let mut slot = slot.try_borrow_mut().ok()?;
            let at = slot.iter().position(&which)?;
            Some(slot.swap_remove(at))
        })
        .ok()
        .flatten()?;
    // SAFETY: このスレッドで `SetTimer` が返した番号
    let _ = unsafe { KillTimer(None, armed.timer) };
    Some(armed)
}

extern "system" fn tick(_hwnd: HWND, _message: u32, timer: usize, _time: u32) {
    let _ = guarded("the review timer", || {
        match take(|a| a.timer == timer) {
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
        assert!(arm(Use::Review, 20, move || count.set(count.get() + 1)));
        pump(150);
        assert_eq!(fired.get(), 1);
        // 止めたものは、呼ばない
        let count = Rc::clone(&fired);
        assert!(arm(Use::Review, 20, move || count.set(count.get() + 1)));
        disarm(Use::Review);
        pump(100);
        assert_eq!(fired.get(), 1);
        // 掛け直すと、前のものは呼ばない
        let first = Rc::clone(&fired);
        assert!(arm(Use::Review, 20, move || first.set(first.get() + 10)));
        let second = Rc::clone(&fired);
        assert!(arm(Use::Review, 20, move || second.set(second.get() + 1)));
        pump(150);
        assert_eq!(fired.get(), 2);
        // 使い道が違えば、両方とも呼ぶ。止めるのも別々
        let (a, b, c) = (Rc::clone(&fired), Rc::clone(&fired), Rc::clone(&fired));
        assert!(arm(Use::Review, 20, move || a.set(a.get() + 1)));
        assert!(arm(Use::Correct, 20, move || b.set(b.get() + 10)));
        pump(150);
        assert_eq!(fired.get(), 13);
        assert!(arm(Use::Correct, 20, move || c.set(c.get() + 100)));
        disarm(Use::Review);
        pump(150);
        assert_eq!(fired.get(), 113);
    }

    /// 打鍵のたびに増える手間(タイマーを止めて、掛け直す)。測るだけなので、ふだんは動かさない。
    #[test]
    #[ignore]
    fn measure_arm_and_disarm() {
        let n = 20_000;
        let start = Instant::now();
        for _ in 0..n {
            arm(Use::Review, 800, || {});
            disarm(Use::Review);
        }
        let each = start.elapsed() / n;
        println!("arm + disarm: {each:?} each");
    }
}
