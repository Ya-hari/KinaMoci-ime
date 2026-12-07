//! テキストサービス本体(TSF の `ITfTextInputProcessorEx`)。
//!
//! 流れ:
//! 1. ユーザーが「KinaMoci」を選ぶと、アプリごとに、このオブジェクトが作られて `Activate` が呼ばれる。
//!    ここで、キー入力を受け取る口(`ITfKeyEventSink`)をシステムに登録する
//! 2. キーが押されるたびに、`OnTestKeyDown`(受け取るか)と `OnKeyDown`(実際の処理)が呼ばれる
//! 3. 入力中の文字列は、アプリの文字入力欄に「コンポジション」(下線付きの仮の文字)として出す。
//!    アプリの文字を書き換えるときは、必ず「編集セッション」の中で行う(TSF の決まり)
//!
//! キーの処理は、`backend.rs` の `Backend` に任せる(サーバーにつながっていればサーバー、つながらなければ DLL の中の簡単な動き)。
//! ここは、返ってきた「確定した文字」と「入力中の文字」を、アプリの画面に反映するだけ。

use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use kinamoci_core::romaji::RomajiTable;
use kinamoci_core::session::{Key, KeyEvent, Output, PreeditState};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, GUID_PROP_ATTRIBUTE, IEnumTfDisplayAttributeInfo, ITfCategoryMgr,
    ITfComposition, ITfCompositionSink, ITfCompositionSink_Impl, ITfContext, ITfContextComposition,
    ITfDisplayAttributeInfo, ITfDisplayAttributeProvider, ITfDisplayAttributeProvider_Impl,
    ITfEditSession, ITfEditSession_Impl, ITfInsertAtSelection, ITfKeyEventSink,
    ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfRange, ITfTextInputProcessor_Impl,
    ITfTextInputProcessorEx, ITfTextInputProcessorEx_Impl, ITfThreadMgr, TF_AE_NONE, TF_ANCHOR_END,
    TF_ANCHOR_START, TF_ES_READWRITE, TF_ES_SYNC, TF_IAS_NOQUERY, TF_IAS_QUERYONLY, TF_SELECTION,
    TF_SELECTIONSTYLE,
};
use windows::core::{BOOL, GUID, IUnknownImpl, Interface, Ref, Result, implement};

use kinamoci_core::app_modes;

use crate::backend::Backend;
use crate::com::{OBJECT_COUNT, call, guarded};
use crate::display_attribute;
use crate::guids::{GUID_DISPLAY_ATTRIBUTE_CONVERTED, GUID_DISPLAY_ATTRIBUTE_INPUT};
use crate::keys;
use crate::log::log;
use crate::pipe_connector::PipeConnector;
use crate::preserved_keys;
use crate::stop;

/// ローマ字の表は、どのアプリでも同じなので、1度だけ作る(`Arc` で共有する)。
fn romaji_table() -> Arc<RomajiTable> {
    static TABLE: OnceLock<Arc<RomajiTable>> = OnceLock::new();
    Arc::clone(TABLE.get_or_init(|| Arc::new(RomajiTable::builtin())))
}

/// UTF-16 の文字列(末尾の 0 なし)。
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// 動いているアプリの実行ファイルの名前(ログと、アプリごとの最初の入力モード)。
fn exe_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "?".to_string())
}

/// ログに書く、どのアプリで・どの DLL で動いているかの説明。
fn process_summary() -> String {
    let exe = exe_name();
    let dll = crate::registration::dll_path().unwrap_or_else(|_| "?".to_string());
    format!("app={exe} dll={dll} version={}", env!("CARGO_PKG_VERSION"))
}

// ---- 編集セッション ----------------------------------------------------------

type Task = Box<dyn FnOnce(u32) -> Result<()>>;

/// アプリの文字を読み書きするための「編集セッション」。渡された処理を、1度だけ実行する。
#[implement(ITfEditSession)]
struct EditSession {
    task: RefCell<Option<Task>>,
}

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        guarded("DoEditSession", || {
            let task = self.task.borrow_mut().take();
            match task {
                Some(task) => task(ec),
                None => Ok(()),
            }
        })
    }
}

/// `task` を、編集セッションの中で実行する(同期。終わってから戻る)。
fn run_edit_session(
    context: &ITfContext,
    client_id: u32,
    task: impl FnOnce(u32) -> Result<()> + 'static,
) -> Result<()> {
    let session: ITfEditSession = EditSession {
        task: RefCell::new(Some(Box::new(task))),
    }
    .into();
    let hr = call!(context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READWRITE))?;
    hr.ok()
}

/// 入力中の文字列の範囲に、下線の見た目を付ける。
fn set_display_attribute(context: &ITfContext, ec: u32, range: &ITfRange, atom: u32) -> Result<()> {
    let property = call!(context.GetProperty(&GUID_PROP_ATTRIBUTE))?;
    let value = VARIANT::from(atom as i32);
    call!(property.SetValue(ec, range, &value))
}

/// 見た目を消す(確定した文字に、下線が残らないように)。
fn clear_display_attribute(context: &ITfContext, ec: u32, range: &ITfRange) -> Result<()> {
    let property = call!(context.GetProperty(&GUID_PROP_ATTRIBUTE))?;
    call!(property.Clear(ec, range))
}

/// `text` の先頭から `cursor` 文字(Unicode のコードポイント)までの、UTF-16 の長さ。TSF の位置は、UTF-16 の単位で数える。
/// `cursor` が長さを超えていたら、文字列の終わりまで。
fn utf16_offset(text: &str, cursor: usize) -> i32 {
    text.chars()
        .take(cursor)
        .map(|c| c.len_utf16() as i32)
        .sum()
}

/// カーソルを、範囲の先頭から `offset`(UTF-16 の単位)の位置に置く。範囲の長さを超えるときは、終わりに置く。
fn move_caret_to(context: &ITfContext, ec: u32, range: &ITfRange, offset: i32) -> Result<()> {
    let caret = call!(range.Clone())?;
    call!(caret.Collapse(ec, TF_ANCHOR_START))?;
    if offset > 0 {
        let mut moved = 0i32;
        // 空になった範囲の終わりを進めて、そこに畳む(`offset` が長さを超えても、範囲の終わりで止まる)
        call!(caret.ShiftEnd(ec, offset, &mut moved, std::ptr::null()))?;
        call!(caret.Collapse(ec, TF_ANCHOR_END))?;
    }
    let selection = TF_SELECTION {
        range: ManuallyDrop::new(Some(caret)),
        style: TF_SELECTIONSTYLE {
            ase: TF_AE_NONE,
            fInterimChar: false.into(),
        },
    };
    let result = call!(context.SetSelection(ec, std::slice::from_ref(&selection)));
    // `TF_SELECTION` の `range` は、自動では解放されない(`ManuallyDrop`)ので、ここで手放す
    drop(ManuallyDrop::into_inner(selection.range));
    result
}

/// カーソルを、範囲の終わりに置く。
fn move_caret_to_end(context: &ITfContext, ec: u32, range: &ITfRange) -> Result<()> {
    let end = call!(range.Clone())?;
    call!(end.Collapse(ec, TF_ANCHOR_END))?;
    let selection = TF_SELECTION {
        range: ManuallyDrop::new(Some(end)),
        style: TF_SELECTIONSTYLE {
            ase: TF_AE_NONE,
            fInterimChar: false.into(),
        },
    };
    let result = call!(context.SetSelection(ec, std::slice::from_ref(&selection)));
    drop(ManuallyDrop::into_inner(selection.range));
    result
}

/// 入力中の文字列(`text`)を、コンポジションとして画面に出す。コンポジションがなければ、始める。
fn show_preedit(
    context: ITfContext,
    client_id: u32,
    sink: ITfCompositionSink,
    composition: Rc<RefCell<Option<ITfComposition>>>,
    text: String,
    cursor: usize,
    atom: u32,
) -> Result<()> {
    let session_context = context.clone();
    run_edit_session(&context, client_id, move |ec| {
        let context = session_context;
        let existing = composition.borrow().clone();
        let range = match existing {
            Some(composition) => call!(composition.GetRange())?,
            None => {
                // いまのカーソルの位置(何も書き込まない)から、コンポジションを始める
                let insert: ITfInsertAtSelection = context.cast()?;
                let at = call!(insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[]))?;
                let starter: ITfContextComposition = context.cast()?;
                let started = call!(starter.StartComposition(ec, &at, &sink))?;
                let range = call!(started.GetRange())?;
                *composition.borrow_mut() = Some(started);
                range
            }
        };
        call!(range.SetText(ec, 0, &wide(&text)))?;
        set_display_attribute(&context, ec, &range, atom)?;
        // サーバーが教えたカーソルの位置(読みの途中でも、そこに置く)
        move_caret_to(&context, ec, &range, utf16_offset(&text, cursor))
    })
}

/// コンポジションを終える。`Some(text)` なら、その文字で確定する。`None` なら、入力中の文字を消す(取り消し)。
fn finish_composition(
    context: ITfContext,
    client_id: u32,
    composition: Rc<RefCell<Option<ITfComposition>>>,
    committed: Option<String>,
) -> Result<()> {
    let session_context = context.clone();
    run_edit_session(&context, client_id, move |ec| {
        let context = session_context;
        let existing = composition.borrow_mut().take();
        let Some(composition) = existing else {
            // 入力中の文字が、画面にない(アプリが、すでに終わらせた)。確定する文字だけ、カーソルの位置に入れる
            if let Some(text) = committed.filter(|t| !t.is_empty()) {
                let insert: ITfInsertAtSelection = context.cast()?;
                call!(insert.InsertTextAtSelection(ec, TF_IAS_NOQUERY, &wide(&text)))?;
            }
            return Ok(());
        };
        let range = call!(composition.GetRange())?;
        call!(range.SetText(ec, 0, &wide(committed.as_deref().unwrap_or(""))))?;
        if committed.is_some() {
            // 確定した文字に下線が残らないようにして、カーソルを文字の後ろに置く
            let _ = clear_display_attribute(&context, ec, &range);
            move_caret_to_end(&context, ec, &range)?;
        }
        call!(composition.EndComposition(ec))
    })
}

// ---- テキストサービス --------------------------------------------------------

struct State {
    /// `Activate` で受け取ったスレッドマネージャー。`None` なら、動いていない(まだ、または、止めた)
    thread_mgr: Option<ITfThreadMgr>,
    client_id: u32,
    /// 「入力中」(読みを打っている)の見た目の ID(TSF の「GUID アトム」)
    input_atom: u32,
    /// 「変換後」(候補を選んでいる)の見た目の ID
    converted_atom: u32,
    /// キーの処理の担当(サーバー、またはローカル)
    backend: Backend<PipeConnector>,
}

#[implement(
    ITfTextInputProcessorEx,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfDisplayAttributeProvider
)]
pub struct TextService {
    state: RefCell<State>,
    /// 画面に出ている、入力中の文字列(コンポジション)。編集セッションの中の処理と共有する
    composition: Rc<RefCell<Option<ITfComposition>>>,
}

impl TextService {
    pub fn new() -> TextService {
        OBJECT_COUNT.fetch_add(1, Ordering::SeqCst);
        TextService {
            state: RefCell::new(State {
                thread_mgr: None,
                client_id: 0,
                input_atom: 0,
                converted_atom: 0,
                backend: Backend::new(
                    PipeConnector,
                    romaji_table(),
                    Some(app_modes::exe_app_id(&exe_name())),
                ),
            }),
            composition: Rc::new(RefCell::new(None)),
        }
    }

    /// 状態を借りて `f` を呼ぶ。すでに借りられていたら(同じスレッドで入れ子に呼ばれたとき)何もせず `None`。
    fn with_state<R>(&self, f: impl FnOnce(&mut State) -> R) -> Option<R> {
        self.state.try_borrow_mut().ok().map(|mut s| f(&mut s))
    }

    /// 動いている(`Activate` 済み)か。
    fn is_active(&self) -> bool {
        self.state
            .try_borrow()
            .is_ok_and(|s| s.thread_mgr.is_some())
    }

    /// このキーの、IME への入力。動いていないとき、IME が何もしないキー(Shift など)のときは `None`。
    fn key_event(&self, wparam: WPARAM, lparam: LPARAM) -> Option<KeyEvent> {
        if !self.is_active() {
            return None;
        }
        // lparam のビット 16〜23 が、スキャンコード
        let scancode = ((lparam.0 >> 16) & 0xFF) as u32;
        keys::to_event(wparam.0 as u32, scancode)
    }

    /// 入力が止まった状態に戻す(失敗したときなど)。画面の文字は、そのまま残る。
    fn reset(&self) {
        if let Ok(mut composition) = self.composition.try_borrow_mut() {
            *composition = None;
        }
        self.with_state(|s| s.backend.reset());
    }
}

impl Default for TextService {
    fn default() -> TextService {
        TextService::new()
    }
}

impl Drop for TextService {
    fn drop(&mut self) {
        OBJECT_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ITfTextInputProcessor_Impl for TextService_Impl {
    fn Activate(&self, ptim: Ref<ITfThreadMgr>, tid: u32) -> Result<()> {
        self.ActivateEx(ptim, tid, 0)
    }

    fn Deactivate(&self) -> Result<()> {
        guarded("Deactivate", || {
            let taken = self.with_state(|s| {
                let taken = (s.thread_mgr.take(), s.client_id);
                s.client_id = 0;
                s.backend.activate();
                taken
            });
            // 起動していなかった(Activate が呼ばれていない)ときは、何もログに書かない
            let was_active = matches!(taken, Some((Some(_), _)));
            if let Some((Some(thread_mgr), client_id)) = taken
                && let Ok(keystroke) = thread_mgr.cast::<ITfKeystrokeMgr>()
            {
                preserved_keys::unpreserve(&keystroke);
                let _ = call!(keystroke.UnadviseKeyEventSink(client_id));
            }
            if let Ok(mut composition) = self.composition.try_borrow_mut() {
                *composition = None;
            }
            if was_active {
                log!("deactivated");
            }
            Ok(())
        })
    }
}

impl ITfTextInputProcessorEx_Impl for TextService_Impl {
    fn ActivateEx(&self, ptim: Ref<ITfThreadMgr>, tid: u32, _flags: u32) -> Result<()> {
        guarded("Activate", || {
            let thread_mgr = ptim.ok()?.clone();
            // 困ったときの止め方: 緊急停止のファイルがあれば(読めないときも)、キーを何も受け取らない(アンインストールしなくてよい)
            if let Some(reason) = stop::check() {
                log!("stopped, not taking keys: {}", reason.describe());
                return Ok(());
            }
            let categories: ITfCategoryMgr = call!(CoCreateInstance(
                &CLSID_TF_CategoryMgr,
                None,
                CLSCTX_INPROC_SERVER
            ))?;
            let atom = call!(categories.RegisterGUID(&GUID_DISPLAY_ATTRIBUTE_INPUT))?;
            let converted_atom = call!(categories.RegisterGUID(&GUID_DISPLAY_ATTRIBUTE_CONVERTED))?;

            let sink: ITfKeyEventSink = self.to_interface();
            let keystroke: ITfKeystrokeMgr = thread_mgr.cast()?;
            call!(keystroke.AdviseKeyEventSink(tid, &sink, true))?;
            preserved_keys::preserve(&keystroke, tid);

            self.with_state(|s| {
                s.thread_mgr = Some(thread_mgr);
                s.client_id = tid;
                s.input_atom = atom;
                s.converted_atom = converted_atom;
                // つなぎ直しの記録を消す。サーバーには、最初のキーのときにつなぐ
                s.backend.activate();
            });
            log!("activated: {}", process_summary());
            Ok(())
        })
    }
}

impl ITfKeyEventSink_Impl for TextService_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> Result<()> {
        guarded("OnSetFocus", || {
            // フォーカスが外れたとき、入力中だったら、状態を捨てる。画面の文字は、そのまま残る。
            // (アプリは、フォーカスが移るときに、コンポジションを終わらせる。次の入力は、新しく始まる)
            let composing = self
                .state
                .try_borrow()
                .is_ok_and(|s| s.backend.is_composing());
            if !fforeground.as_bool() && composing {
                self.reset();
            }
            Ok(())
        })
    }

    fn OnTestKeyDown(&self, _pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        guarded("OnTestKeyDown", || {
            let Some(event) = self.key_event(wparam, lparam) else {
                return Ok(BOOL::from(false));
            };
            let eaten = self
                .with_state(|s| s.backend.test_key(&event))
                .unwrap_or(false);
            Ok(BOOL::from(eaten))
        })
    }

    fn OnTestKeyUp(&self, _pic: Ref<ITfContext>, _wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn OnKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        guarded("OnKeyDown", || {
            let Some(event) = self.key_event(wparam, lparam) else {
                return Ok(BOOL::from(false));
            };
            self.handle_key(pic, &event)
        })
    }

    fn OnKeyUp(&self, _pic: Ref<ITfContext>, _wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn OnPreservedKey(&self, pic: Ref<ITfContext>, rguid: *const GUID) -> Result<BOOL> {
        guarded("OnPreservedKey", || {
            // SAFETY: TSF が渡す GUID のポインタ。null なら `None`
            let guid = unsafe { rguid.as_ref() };
            if !self.is_active() || !guid.is_some_and(preserved_keys::is_toggle) {
                return Ok(BOOL::from(false));
            }
            self.handle_key(pic, &KeyEvent::new(Key::ToggleMode))
        })
    }
}

impl TextService_Impl {
    /// キーを処理して、画面に反映する。受け取ったら `true`。
    fn handle_key(&self, pic: Ref<ITfContext>, event: &KeyEvent) -> Result<BOOL> {
        let Some(out) = self.with_state(|s| s.backend.send_key(event)) else {
            return Ok(BOOL::from(false));
        };
        if !out.consumed {
            return Ok(BOOL::from(false));
        }
        let context = pic.ok()?.clone();
        if let Err(e) = self.apply(context, out) {
            // 失敗したときは、入力中の状態を捨てて、次のキーからやり直せるようにする
            log!("handling a key failed ({:?}): {e}", event.key);
            self.reset();
        }
        Ok(BOOL::from(true))
    }

    /// `Backend` が返した内容を、画面に反映する。確定した文字を先に入れて、そのあと、入力中の文字を出す。
    fn apply(&self, context: ITfContext, out: Output) -> Result<()> {
        let Some((client_id, input_atom, converted_atom)) =
            self.with_state(|s| (s.client_id, s.input_atom, s.converted_atom))
        else {
            return Ok(());
        };
        let composition = Rc::clone(&self.composition);
        let Some(preedit) = out.preedit else {
            // 入力中の文字がない: 確定する(または、あれば消す)
            return finish_composition(context, client_id, composition, out.committed);
        };
        if out.committed.is_some() {
            finish_composition(
                context.clone(),
                client_id,
                Rc::clone(&composition),
                out.committed,
            )?;
        }
        let atom = match preedit.state {
            PreeditState::Input => input_atom,
            PreeditState::Converting => converted_atom,
        };
        let sink: ITfCompositionSink = self.to_interface();
        show_preedit(
            context,
            client_id,
            sink,
            composition,
            preedit.text,
            preedit.cursor,
            atom,
        )
    }
}

impl ITfCompositionSink_Impl for TextService_Impl {
    /// アプリの側が、コンポジションを終わらせたとき(クリックで別の場所に移ったときなど)。
    /// 文字は、そのまま画面に残るので、こちらの状態だけを空にする。
    fn OnCompositionTerminated(
        &self,
        _ecwrite: u32,
        _pcomposition: Ref<ITfComposition>,
    ) -> Result<()> {
        guarded("OnCompositionTerminated", || {
            self.reset();
            Ok(())
        })
    }
}

impl ITfDisplayAttributeProvider_Impl for TextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(display_attribute::new_enum())
    }

    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        display_attribute::find(guid)
    }
}

#[cfg(test)]
mod tests {
    use super::utf16_offset;

    #[test]
    fn the_caret_offset_counts_utf16_units() {
        assert_eq!(utf16_offset("きょうは", 0), 0);
        assert_eq!(utf16_offset("きょうは", 2), 2);
        // 範囲を超えたら、終わりまで
        assert_eq!(utf16_offset("きょうは", 99), 4);
        // サロゲートペアの文字は、UTF-16 で 2 つ(「𠮷」は U+20BB7)
        assert_eq!(utf16_offset("𠮷野家", 1), 2);
        assert_eq!(utf16_offset("𠮷野家", 2), 3);
        assert_eq!(utf16_offset("", 3), 0);
    }
}
