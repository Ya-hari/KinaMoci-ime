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

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use kinamoci_core::romaji::RomajiTable;
use kinamoci_core::session::{Key, KeyEvent, Mode, Notice, Output, Preedit, PreeditState};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, GUID_PROP_ATTRIBUTE, IEnumTfDisplayAttributeInfo, ITfCategoryMgr,
    ITfComposition, ITfCompositionSink, ITfCompositionSink_Impl, ITfContext, ITfContextComposition,
    ITfContextView, ITfDisplayAttributeInfo, ITfDisplayAttributeProvider,
    ITfDisplayAttributeProvider_Impl, ITfEditSession, ITfEditSession_Impl, ITfInsertAtSelection,
    ITfKeyEventSink, ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfRange, ITfSource,
    ITfTextInputProcessor_Impl, ITfTextInputProcessorEx, ITfTextInputProcessorEx_Impl,
    ITfTextLayoutSink, ITfTextLayoutSink_Impl, ITfThreadMgr, TF_AE_NONE, TF_ANCHOR_END,
    TF_ANCHOR_START, TF_CONTEXT_EDIT_CONTEXT_FLAGS, TF_DEFAULT_SELECTION, TF_ES_ASYNCDONTCARE,
    TF_ES_READ, TF_ES_READWRITE, TF_ES_SYNC, TF_IAS_QUERYONLY, TF_SELECTION, TF_SELECTIONSTYLE,
    TfLayoutCode,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GUITHREADINFO, GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindowRect,
};
use windows::core::{
    BOOL, ComObject, GUID, IUnknown, IUnknownImpl, Interface, Ref, Result, implement,
};

use kinamoci_core::app_modes;
use kinamoci_ipc::ime::{Candidates, CandidatesKind, ReviewSuggestion, WindowLook};

use crate::backend::{self, Asked, Backend, Corrected};
use crate::candidate_layout::{self, Rect, Style};
use crate::candidate_window::CandidateWindow;
use crate::com::{KeepLoaded, call, guarded};
use crate::context_state::keyboard_disabled;
use crate::display_attribute;
use crate::guids::{
    GUID_DISPLAY_ATTRIBUTE_CONVERTED, GUID_DISPLAY_ATTRIBUTE_INPUT, GUID_DISPLAY_ATTRIBUTE_TARGET,
    GUID_KEY_VOICE,
};
use crate::input_mode;
use crate::input_scope;
use crate::keys;
use crate::lang_bar::{self, ModeButton};
use crate::log::log;
use crate::mode_query::{self, ModeQuery};
use crate::pipe_connector::PipeConnector;
use crate::preserved_keys;
use crate::review_overlay::{self, ReviewOverlay, Segment};
use crate::review_timer::{self, Use};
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
    _keep: KeepLoaded,
}

impl EditSession {
    fn create(task: impl FnOnce(u32) -> Result<()> + 'static) -> ITfEditSession {
        EditSession {
            task: RefCell::new(Some(Box::new(task))),
            _keep: KeepLoaded::new(),
        }
        .into()
    }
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

/// `task` を、編集セッションの中で実行する。`when` が `TF_ES_SYNC` なら、終わってから戻る。
/// キーの処理の外(クリックなど)では、同期を断るアプリがあるので、`TF_ES_ASYNCDONTCARE` にする。
fn run_edit_session(
    context: &ITfContext,
    client_id: u32,
    when: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
    task: impl FnOnce(u32) -> Result<()> + 'static,
) -> Result<()> {
    let session = EditSession::create(task);
    let hr = call!(context.RequestEditSession(client_id, &session, when | TF_ES_READWRITE))?;
    hr.ok()
}

/// いまの入力欄が、学習しない場所(パスワード欄など)かを、読み取りの編集セッションで調べる。
/// キーの処理の中で呼ぶ(同期)。アプリが断ったときは、エラー。
fn read_private_field(context: &ITfContext, client_id: u32) -> Result<bool> {
    let found = Rc::new(Cell::new(false));
    let out = Rc::clone(&found);
    let inner = context.clone();
    let session = EditSession::create(move |ec| {
        out.set(input_scope::is_private_field(&inner, ec)?);
        Ok(())
    });
    let hr = call!(context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ))?;
    hr.ok()?;
    Ok(found.get())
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

/// 候補ウィンドウを出す場所。
#[derive(Clone, Copy)]
struct Anchor {
    /// `range` の画面の上の位置
    rect: Rect,
    /// 文書を表示している窓(窓の持ち主にする)
    owner: Option<HWND>,
    /// アプリが答えた、文字の位置か(`false` は、代わりの位置。レイアウトが決まったら、読み直す)
    exact: bool,
}

/// `range` の文字の、画面の上の位置。アプリが教えられないとき(レイアウトがまだ、など)は、
/// システムのキャレット、それもなければ文書の窓の下のほうで代わりにする。
fn text_position(context: &ITfContext, ec: u32, range: &ITfRange) -> Option<Anchor> {
    let view = call!(context.GetActiveView()).ok()?;
    let owner = call!(view.GetWnd()).ok().filter(|hwnd| !hwnd.is_invalid());
    let ask = |range: &ITfRange| -> Result<Rect> {
        let mut rect = RECT::default();
        let mut clipped = BOOL::default();
        call!(view.GetTextExt(ec, range, &mut rect, &mut clipped))?;
        // 位置を知らないアプリは、全部 0 を返すことがある
        if rect == RECT::default() {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        Ok(Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    };
    let first = ask(range);
    if let Ok(rect) = first {
        return Some(Anchor {
            rect,
            owner,
            exact: true,
        });
    }
    // 範囲の全部の位置は分からなくても、一部(先頭の 1 文字、先頭、末尾)なら答えるアプリがある
    let mut tried = vec![format!("whole: {}", describe(&first))];
    for (name, start, end) in [
        ("first", 0, 1),
        ("start", 0, 0),
        ("end", i32::MAX, i32::MAX),
    ] {
        let Some(part) = narrowed(ec, range, start, end) else {
            continue;
        };
        let answer = ask(&part);
        tried.push(format!("{name}: {}", describe(&answer)));
        if let Ok(rect) = answer {
            log_anchor_failure(&tried, true, true);
            return Some(Anchor {
                rect,
                owner,
                exact: true,
            });
        }
    }
    let fallback = fallback_rect(owner);
    log_anchor_failure(&tried, false, fallback.is_some());
    fallback.map(|rect| Anchor {
        rect,
        owner,
        exact: false,
    })
}

fn describe(answer: &Result<Rect>) -> String {
    match answer {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("{:#010X}", e.code().0),
    }
}

/// `range` の、`start` から `end`(`i32::MAX` は末尾)までの部分。空の範囲は、その位置に畳む。
fn narrowed(ec: u32, range: &ITfRange, start: i32, end: i32) -> Option<ITfRange> {
    let part = call!(range.Clone()).ok()?;
    let mut moved = 0i32;
    if start == i32::MAX {
        call!(part.Collapse(ec, TF_ANCHOR_END)).ok()?;
        return Some(part);
    }
    call!(part.Collapse(ec, TF_ANCHOR_START)).ok()?;
    if end > 0 {
        call!(part.ShiftEnd(ec, end, &mut moved, std::ptr::null())).ok()?;
    }
    Some(part)
}

/// `GetTextExt` が使えないアプリ(Electron の一部など)での、代わりの位置。
/// 1. システムのキャレット(`GetGUIThreadInfo`)。アプリが置いていれば、いちばん正確
/// 2. 文書の窓の左下の近く(入力欄は、たいてい下にある)
fn fallback_rect(owner: Option<HWND>) -> Option<Rect> {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..GUITHREADINFO::default()
    };
    // SAFETY: `info` は、`cbSize` を入れた、有効な構造体。0 は、いまの前面のスレッド
    if unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() && !info.hwndCaret.is_invalid() {
        let caret = info.rcCaret;
        let mut top_left = POINT {
            x: caret.left,
            y: caret.top,
        };
        let mut bottom_right = POINT {
            x: caret.right,
            y: caret.bottom,
        };
        // SAFETY: 窓のハンドルは、いま OS が返したもの。座標は、画面の座標に直すだけ
        let mapped = unsafe {
            ClientToScreen(info.hwndCaret, &mut top_left).as_bool()
                && ClientToScreen(info.hwndCaret, &mut bottom_right).as_bool()
        };
        if mapped && bottom_right.y > top_left.y {
            return Some(Rect {
                left: top_left.x,
                top: top_left.y,
                right: bottom_right.x,
                bottom: bottom_right.y,
            });
        }
    }
    let window = owner?;
    let mut area = RECT::default();
    // SAFETY: `area` は、書き込める有効な構造体
    unsafe { GetWindowRect(window, &mut area) }.ok()?;
    if area.right <= area.left || area.bottom <= area.top {
        return None;
    }
    let height = 24;
    let top = (area.bottom - 56).max(area.top);
    Some(Rect {
        left: area.left + 16,
        top,
        right: area.left + 17,
        bottom: top + height,
    })
}

/// 位置が取れなかった理由を、1 つのアプリ(プロセス)につき 1 度だけ、ログに書く。
/// 画面の位置の取り方ごとの結果と、OS のキャレットの状態も書く(原因を調べるため)。
fn log_anchor_failure(tried: &[String], partial: bool, fallback_found: bool) {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..GUITHREADINFO::default()
    };
    // SAFETY: `info` は、`cbSize` を入れた、有効な構造体
    let caret = match unsafe { GetGUIThreadInfo(0, &mut info) } {
        Ok(()) => format!(
            "hwndCaret={:?} rcCaret=({},{},{},{})",
            info.hwndCaret.0,
            info.rcCaret.left,
            info.rcCaret.top,
            info.rcCaret.right,
            info.rcCaret.bottom
        ),
        Err(e) => format!("GetGUIThreadInfo failed: {e}"),
    };
    log!(
        "cannot read the text position [{}]; part ok: {partial}; os caret: {caret}; fallback: {fallback_found}",
        tried.join(", ")
    );
}

/// [`caret_anchor`] の中身(編集セッションの中で呼ぶ)。
fn caret_position(context: &ITfContext, ec: u32) -> Result<Option<Anchor>> {
    let mut selection = [TF_SELECTION::default()];
    let mut fetched = 0;
    call!(context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut selection, &mut fetched))?;
    let [selection] = selection;
    // `range` は、受け取った側が手放す
    Ok(ManuallyDrop::into_inner(selection.range)
        .and_then(|range| text_position(context, ec, &range)))
}

/// いまのカーソルの、画面の上の位置(読み取りだけ。文書は変えない)。アプリが教えられなければ `None`。
fn caret_anchor(context: &ITfContext, client_id: u32) -> Option<Anchor> {
    let found = Rc::new(Cell::new(None));
    let out = Rc::clone(&found);
    let session_context = context.clone();
    let read = run_edit_session(context, client_id, TF_ES_SYNC, move |ec| {
        out.set(caret_position(&session_context, ec)?);
        Ok(())
    });
    // 位置が読めないアプリでは、知らせを出さないだけ
    read.ok()?;
    found.get()
}

/// この入力欄を表示している窓が、いま手前にあるか。窓が分からなければ `None`。
fn in_front(context: &ITfContext) -> Option<bool> {
    let view = call!(context.GetActiveView()).ok()?;
    let owner = call!(view.GetWnd()).ok().filter(|w| !w.is_invalid())?;
    Some(is_foreground(owner))
}

/// 候補の対象の部分(変換中は、選んでいる文節。入力中は、予測が置き換える末尾)。
#[derive(Clone, Copy)]
struct Clause {
    /// 先頭からの、始まりと終わり(UTF-16 の単位)
    start: i32,
    end: i32,
    /// 太い下線の見た目の ID。`None` なら、下線は変えず、窓の位置にだけ使う
    atom: Option<u32>,
}

/// `range` の中の、`start` から `end` までの範囲。
fn sub_range(ec: u32, range: &ITfRange, start: i32, end: i32) -> Result<ITfRange> {
    let part = call!(range.Clone())?;
    call!(part.Collapse(ec, TF_ANCHOR_START))?;
    let mut moved = 0i32;
    // 空の範囲の終わりを先に進めてから、始まりを進める
    call!(part.ShiftEnd(ec, end, &mut moved, std::ptr::null()))?;
    call!(part.ShiftStart(ec, start, &mut moved, std::ptr::null()))?;
    Ok(part)
}

/// 対象の部分の範囲を返す。見た目の指定があれば、付ける。
fn mark_clause(
    context: &ITfContext,
    ec: u32,
    range: &ITfRange,
    clause: Clause,
) -> Result<ITfRange> {
    let part = sub_range(ec, range, clause.start, clause.end)?;
    if let Some(atom) = clause.atom {
        set_display_attribute(context, ec, &part, atom)?;
    }
    Ok(part)
}

/// 画面に出す内容。
struct Shown {
    text: String,
    /// カーソルの位置(文字の数)
    cursor: usize,
    /// 全体の見た目の ID
    atom: u32,
    /// 選んでいる文節(変換中だけ)
    clause: Option<Clause>,
    /// 候補ウィンドウを出すときは、ここに位置を入れる
    anchor: Option<Rc<Cell<Option<Anchor>>>>,
}

/// 入力中の文字を書いたあとに、候補の窓を出すのに要るもの。
struct AfterPreedit {
    candidates: Option<Candidates>,
    message: Option<&'static str>,
    /// 音声入力の様子
    voice: Option<String>,
    clause: Option<Clause>,
    /// 書くときに調べた、窓の位置
    anchor: Rc<Cell<Option<Anchor>>>,
}

/// 入力中の文字列を、コンポジションとして画面に出す。コンポジションがなければ、始める。
fn show_preedit(
    context: ITfContext,
    client_id: u32,
    sink: ITfCompositionSink,
    composition: Rc<RefCell<Option<ITfComposition>>>,
    shown: Shown,
) -> Result<()> {
    let inner = context.clone();
    run_edit_session(&context, client_id, TF_ES_SYNC, move |ec| {
        write_preedit(&inner, ec, &sink, &composition, shown)
    })
}

/// [`show_preedit`] の中身(編集セッションの中で呼ぶ)。
fn write_preedit(
    context: &ITfContext,
    ec: u32,
    sink: &ITfCompositionSink,
    composition: &RefCell<Option<ITfComposition>>,
    shown: Shown,
) -> Result<()> {
    let Shown {
        text,
        cursor,
        atom,
        clause,
        anchor,
    } = shown;
    let existing = composition.borrow().clone();
    let range = match existing {
        Some(composition) => call!(composition.GetRange())?,
        None => {
            // いまのカーソルの位置(何も書き込まない)から、コンポジションを始める
            let insert: ITfInsertAtSelection = context.cast()?;
            let at = call!(insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[]))?;
            let starter: ITfContextComposition = context.cast()?;
            let started = call!(starter.StartComposition(ec, &at, sink))?;
            let range = call!(started.GetRange())?;
            *composition.borrow_mut() = Some(started);
            range
        }
    };
    call!(range.SetText(ec, 0, &wide(&text)))?;
    set_display_attribute(context, ec, &range, atom)?;
    // 選んでいる文節の見た目。付けられなくても、入力は続ける
    let part = clause.and_then(|c| mark_clause(context, ec, &range, c).ok());
    // サーバーが教えたカーソルの位置(読みの途中でも、そこに置く)
    move_caret_to(context, ec, &range, utf16_offset(&text, cursor))?;
    // 候補ウィンドウを出すときは、選んでいる文節の位置を調べる。分からなくても、入力は続ける
    if let Some(anchor) = anchor {
        anchor.set(text_position(context, ec, part.as_ref().unwrap_or(&range)));
    }
    Ok(())
}

/// コンポジションがないときに、`text` をカーソルの位置に入れる(選んでいる文字は、置き換える)。
///
/// `InsertTextAtSelection` で直接は書かない。`TF_IAS_NOQUERY` で書くと、RichEdit(メモ帳など)で、
/// アプリごと落ちる(`textinputframework.dll` の中の NULL の読み取り)。ふつうの入力と同じく、
/// コンポジションを始めて、書いて、すぐ終える。
fn insert_text(
    context: &ITfContext,
    ec: u32,
    text: &str,
    anchor: Option<&Cell<Option<Anchor>>>,
) -> Result<()> {
    let insert: ITfInsertAtSelection = context.cast()?;
    let at = call!(insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[]))?;
    let starter: ITfContextComposition = context.cast()?;
    // コンポジションを断るアプリでは、範囲に直接書く
    let composition = call!(starter.StartComposition(ec, &at, None::<&ITfCompositionSink>)).ok();
    let range = match &composition {
        Some(composition) => call!(composition.GetRange())?,
        None => at,
    };
    call!(range.SetText(ec, 0, &wide(text)))?;
    move_caret_to_end(context, ec, &range)?;
    if let Some(anchor) = anchor {
        anchor.set(text_position(context, ec, &range));
    }
    if let Some(composition) = composition {
        call!(composition.EndComposition(ec))?;
    }
    Ok(())
}

/// コンポジションを終える。`Some(text)` なら、その文字で確定する。`None` なら、入力中の文字を消す(取り消し)。
fn finish_composition(
    context: ITfContext,
    client_id: u32,
    composition: Rc<RefCell<Option<ITfComposition>>>,
    committed: Option<String>,
    when: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
    // 確定した文字の位置を知りたいとき(「準備中」の表示の位置)
    anchor: Option<Rc<Cell<Option<Anchor>>>>,
) -> Result<()> {
    let session_context = context.clone();
    run_edit_session(&context, client_id, when, move |ec| {
        let context = session_context;
        let existing = composition.borrow_mut().take();
        let Some(composition) = existing else {
            // 入力中の文字が、画面にない(入力していないときの全角スペース、アプリがすでに終わらせた、など)
            if let Some(text) = committed.filter(|t| !t.is_empty()) {
                insert_text(&context, ec, &text, anchor.as_deref())?;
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
        if let Some(anchor) = &anchor {
            anchor.set(text_position(&context, ec, &range));
        }
        call!(composition.EndComposition(ec))
    })
}

// ---- テキストサービス --------------------------------------------------------

/// 印を出している間、位置を読み直す間隔(ミリ秒)。
const REVIEW_TRACK_MS: u32 = 150;

/// タスクバーのメニューから音声入力を始めたとき、アプリが手前に戻るまで待つ時間。
const VOICE_FRONT_LIMIT: Duration = Duration::from_secs(3);

/// 送る前の誤変換の知らせの印を出している(出そうとしている)所。
struct Marked {
    context: ITfContext,
    /// 印ごとの、文字ごとの範囲(入力中の文字の先頭からの、UTF-16 の位置)
    marks: Vec<Vec<(i32, i32)>>,
    /// 文書を表示している窓(手前でなくなったら、印を隠す)
    owner: Option<HWND>,
    /// 迷った相手の候補(「もしかして」)。印を出せたら、候補の窓の一番上に足す
    suggestion: Option<ReviewSuggestion>,
    /// 「もしかして」を窓に出した(この間の Tab の 1 回目で、選ぶ)
    offered: bool,
}

/// 印の所を読んだ結果。
struct MarkPlace {
    /// 印の線(行ごと)
    segments: Vec<Segment>,
    /// 文書を表示している窓
    owner: Option<HWND>,
    /// 印の文字を囲む四角(候補の窓が出ていないとき、「もしかして」の窓を、この下に出す)
    area: Rect,
}

/// 印の所の、画面の上の位置(行ごと)と、文書を表示している窓。アプリが位置を答えなければ `None`。
/// 文字ごとに聞く(行をまたぐ文節を、行ごとに引くため)。文字ごとに答えないアプリでは、印の全体を 1 行として聞く。
fn mark_segments(
    context: &ITfContext,
    ec: u32,
    range: &ITfRange,
    marks: &[Vec<(i32, i32)>],
) -> Option<MarkPlace> {
    let view = call!(context.GetActiveView()).ok()?;
    let owner = call!(view.GetWnd()).ok().filter(|hwnd| !hwnd.is_invalid());
    let ask =
        |start: i32, end: i32| -> Option<(i32, i32, i32, i32)> {
            let part = sub_range(ec, range, start, end).ok()?;
            let mut rect = RECT::default();
            let mut clipped = BOOL::default();
            call!(view.GetTextExt(ec, &part, &mut rect, &mut clipped)).ok()?;
            // 位置を知らないアプリは、全部 0 を返すことがある
            (rect != RECT::default() && rect.right > rect.left && rect.bottom > rect.top)
                .then_some((rect.left, rect.top, rect.right, rect.bottom))
        };
    let mut segments = Vec::new();
    let mut area: Option<Rect> = None;
    for chars in marks {
        let rects = match chars
            .iter()
            .map(|&(s, e)| ask(s, e))
            .collect::<Option<Vec<_>>>()
        {
            Some(rects) => rects,
            None => vec![ask(chars.first()?.0, chars.last()?.1)?],
        };
        segments.extend(review_overlay::group_lines(&rects));
        for &(left, top, right, bottom) in &rects {
            area = Some(match area {
                None => Rect {
                    left,
                    top,
                    right,
                    bottom,
                },
                Some(a) => Rect {
                    left: a.left.min(left),
                    top: a.top.min(top),
                    right: a.right.max(right),
                    bottom: a.bottom.max(bottom),
                },
            });
        }
    }
    Some(MarkPlace {
        segments,
        owner,
        area: area?,
    })
}

/// 修飾キーなしの Tab か(「もしかして」を選ぶキー)。
fn is_plain_tab(event: &KeyEvent) -> bool {
    event.key == Key::Tab && event.modifiers == Default::default()
}

/// `owner` の窓(の一番外の窓)が、いま手前にあるか。
fn is_foreground(owner: HWND) -> bool {
    // SAFETY: 窓のハンドルを聞くだけ
    unsafe {
        let front = GetForegroundWindow();
        !front.is_invalid() && GetAncestor(front, GA_ROOT) == GetAncestor(owner, GA_ROOT)
    }
}

struct State {
    /// `Activate` で受け取ったスレッドマネージャー。`None` なら、動いていない(まだ、または、止めた)
    thread_mgr: Option<ITfThreadMgr>,
    client_id: u32,
    /// 「入力中」(読みを打っている)の見た目の ID(TSF の「GUID アトム」)
    input_atom: u32,
    /// 「変換後」(候補を選んでいる)の見た目の ID
    converted_atom: u32,
    /// 「選んでいる文節」の見た目の ID
    target_atom: u32,
    /// キーの処理の担当(サーバー、またはローカル)
    backend: Backend<PipeConnector>,
}

#[implement(
    ITfTextInputProcessorEx,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfDisplayAttributeProvider,
    ITfTextLayoutSink
)]
pub struct TextService {
    state: RefCell<State>,
    /// 画面に出ている、入力中の文字列(コンポジション)。編集セッションの中の処理と共有する
    composition: Rc<RefCell<Option<ITfComposition>>>,
    /// 候補ウィンドウ。`state` を借りていない間に触る(窓の操作の中で、呼び戻されることがある)
    candidate_window: RefCell<CandidateWindow>,
    /// 知らせの窓を出しているか(次のキーで消す)
    notice_shown: Cell<bool>,
    /// タスクバーの入力モードの表示。`state` を借りていない間に触る(言語バーから、呼び戻される)
    indicator: RefCell<Option<ComObject<ModeButton>>>,
    /// Windows に伝えた入力モード(変わったときだけ、書く)
    published_mode: Cell<Option<Mode>>,
    /// サーバーに最初のモードを聞いている途中(捨てると、答えを受け取らない)
    mode_query: RefCell<Option<ModeQuery>>,
    /// 音声入力を始めるキーとして、予約してある Ctrl+Alt つきのキーの番号
    voice_reserved: Cell<Option<u8>>,
    /// 最後に予約を決めたときの、サーバーの答え(まだ決めていなければ `None`)。打つたびに決め直さないため
    voice_decided: Cell<Option<Option<u8>>>,
    /// 入力中の間の、学習しない場所か(入力を始めるときに調べ、入力中は使い回す)
    learning_off: Cell<Option<bool>>,
    /// 入力欄の性質を読めなかったことを、ログに書いたか(打つたびに書かない)
    scope_error_logged: Cell<bool>,
    /// 候補の窓を、代わりの位置に出している間の、読み直しに要るもの(レイアウトが決まったら、正しい位置に動かす)
    relocate: RefCell<Option<Relocate>>,
    /// レイアウトの変化を聞いている入力欄と、その登録の番号
    layout_advise: RefCell<Option<(ITfContext, u32)>>,
    /// 読み直しの結果を、ログに書いたか(1 つのアプリにつき 1 度)
    relocate_logged: Cell<bool>,
    /// キーが来るたびに増える番号。送る前の誤変換の知らせの答えが、そのあとのキーより遅れたら、使わない
    review_key: Rc<Cell<u64>>,
    /// 知らせを待っている入力欄(タイマーが来たら、ここに印を付ける)
    review_context: RefCell<Option<ITfContext>>,
    /// 印を出している所
    review_marked: RefCell<Option<Marked>>,
    /// 印の窓。`state` を借りていない間に触る
    review_overlay: RefCell<ReviewOverlay>,
    /// 印の窓を出せなかったことを、ログに書いたか(1 つのアプリにつき 1 度)
    review_error_logged: Cell<bool>,
    /// 最後に候補の窓に出した見た目(候補がないときに、「もしかして」だけの窓を出すため)
    last_look: RefCell<Option<WindowLook>>,
    /// 音声入力を始めてから、アプリがまだ手前に戻っていないときの、始めた時刻。戻ったら `None`
    voice_waits_front: Cell<Option<Instant>>,
    /// 音声入力を始めたときの、フォーカスのある入力欄(移ったら、録音をやめる)
    voice_home: RefCell<Option<IUnknown>>,
    _keep: KeepLoaded,
}

/// 候補の窓が、アプリの答えでない位置に出ているとき、位置を読み直すための覚え書き。
struct Relocate {
    context: ITfContext,
    candidates: Candidates,
    message: Option<&'static str>,
    clause: Option<Clause>,
}

impl TextService {
    pub fn new() -> TextService {
        TextService {
            state: RefCell::new(State {
                thread_mgr: None,
                client_id: 0,
                input_atom: 0,
                converted_atom: 0,
                target_atom: 0,
                backend: Backend::new(
                    PipeConnector,
                    romaji_table(),
                    Some(app_modes::exe_app_id(&exe_name())),
                ),
            }),
            composition: Rc::new(RefCell::new(None)),
            candidate_window: RefCell::new(CandidateWindow::default()),
            notice_shown: Cell::new(false),
            indicator: RefCell::new(None),
            published_mode: Cell::new(None),
            mode_query: RefCell::new(None),
            voice_reserved: Cell::new(None),
            voice_decided: Cell::new(None),
            learning_off: Cell::new(None),
            scope_error_logged: Cell::new(false),
            relocate: RefCell::new(None),
            layout_advise: RefCell::new(None),
            relocate_logged: Cell::new(false),
            review_key: Rc::new(Cell::new(0)),
            review_context: RefCell::new(None),
            review_marked: RefCell::new(None),
            review_overlay: RefCell::new(ReviewOverlay::default()),
            review_error_logged: Cell::new(false),
            last_look: RefCell::new(None),
            voice_waits_front: Cell::new(None),
            voice_home: RefCell::new(None),
            _keep: KeepLoaded::new(),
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

    /// 送る前の誤変換の知らせを待つのをやめる(キーが来たとき・入力が終わったとき)。出ている印も隠す。
    fn stop_review(&self) {
        review_timer::disarm(Use::Review);
        review_timer::disarm(Use::Correct);
        self.review_key.set(self.review_key.get().wrapping_add(1));
        if let Ok(mut context) = self.review_context.try_borrow_mut() {
            *context = None;
        }
        self.hide_review();
    }

    /// 印の窓を隠して、印の覚えを捨てる。「もしかして」を出していたら、候補の窓から外す。
    fn hide_review(&self) {
        if let Ok(mut overlay) = self.review_overlay.try_borrow_mut() {
            overlay.hide();
        }
        let offered = self
            .review_marked
            .try_borrow_mut()
            .ok()
            .and_then(|mut marked| marked.take())
            .is_some_and(|m| m.offered);
        if offered {
            self.withdraw_suggestion();
        }
    }

    /// 候補ウィンドウを触る。**窓の失敗やパニックは、ここで止めて、キーの処理に影響させない。**
    fn with_candidate_window(&self, f: impl FnOnce(&mut CandidateWindow)) {
        let _ = guarded("the candidate window", || {
            if let Ok(mut window) = self.candidate_window.try_borrow_mut() {
                f(&mut window);
            }
            Ok(())
        });
    }

    /// 出している「もしかして」(Tab で選べるもの)。
    fn offered_suggestion(&self) -> Option<ReviewSuggestion> {
        self.review_marked.try_borrow().ok().and_then(|m| {
            m.as_ref()
                .filter(|m| m.offered)
                .and_then(|m| m.suggestion.clone())
        })
    }

    /// 候補の窓の一番上に「もしかして」の行を足す。候補の窓が出ていなければ、`area`(印の文字)の下に、
    /// この行だけの窓を出す。出せたら `true`。
    fn offer_suggestion(&self, text: &str, area: Rect, owner: Option<HWND>) -> bool {
        let candidates = self
            .with_state(|s| s.backend.candidates().cloned())
            .flatten();
        let look = self.last_look.try_borrow().ok().and_then(|l| l.clone());
        let mut offered = false;
        self.with_candidate_window(|window| {
            // 出ている窓は、その場所のまま中身だけ直す
            let anchor = (!window.is_visible()).then_some(area);
            window.set_suggestion(Some(text.to_string()));
            let result = match &candidates {
                Some(c) => {
                    let (selected, style) = candidate_layout::selection_and_style(c);
                    window.show(
                        &c.items,
                        selected,
                        style,
                        &c.reading,
                        &c.look.clone().or(look).unwrap_or_default(),
                        anchor,
                        owner,
                    )
                }
                None => {
                    window.set_note(None);
                    window.show(
                        &[],
                        None,
                        Style::Input {
                            prediction_start: 0,
                        },
                        "",
                        &look.unwrap_or_default(),
                        anchor,
                        owner,
                    )
                }
            };
            match result {
                Ok(()) => offered = window.is_visible(),
                Err(reason) => {
                    log!("candidate window: {reason}");
                    window.set_suggestion(None);
                    window.hide();
                }
            }
        });
        offered
    }

    /// 「もしかして」の行を、候補の窓から外す(候補がなければ、窓を隠す)。
    fn withdraw_suggestion(&self) {
        let candidates = self
            .with_state(|s| s.backend.candidates().cloned())
            .flatten();
        self.with_candidate_window(|window| {
            window.set_suggestion(None);
            if !window.is_visible() {
                return;
            }
            let Some(c) = candidates else {
                window.hide();
                return;
            };
            let (selected, style) = candidate_layout::selection_and_style(&c);
            let result = window.show(
                &c.items,
                selected,
                style,
                &c.reading,
                &c.look.clone().unwrap_or_default(),
                None,
                None,
            );
            if let Err(reason) = result {
                log!("candidate window: {reason}");
                window.hide();
            }
        });
    }

    /// 音声入力の様子を聞くのをやめる(サーバーの録音は、`Backend` の側で止める)。
    fn stop_following_voice(&self) {
        review_timer::disarm(Use::Voice);
        let home = self.voice_home.try_borrow_mut().map(|mut h| h.take());
        // 借りていない状態で手放す
        drop(home);
    }

    /// いま、フォーカスのある入力欄。
    fn focused_field(&self) -> Option<IUnknown> {
        let thread_mgr = self.with_state(|s| s.thread_mgr.clone()).flatten()?;
        let document = call!(thread_mgr.GetFocus()).ok()?;
        call!(document.GetTop()).ok()?.cast().ok()
    }

    /// 入力が止まった状態に戻す(失敗したときなど)。画面の文字は、そのまま残る。
    fn reset(&self) {
        self.stop_review();
        self.stop_following_voice();
        if let Ok(mut composition) = self.composition.try_borrow_mut() {
            *composition = None;
        }
        self.with_state(|s| s.backend.reset());
        if let Ok(mut relocate) = self.relocate.try_borrow_mut() {
            *relocate = None;
        }
        if let Ok(mut window) = self.candidate_window.try_borrow_mut() {
            window.hide();
        }
    }
}

impl Default for TextService {
    fn default() -> TextService {
        TextService::new()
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
            self.set_mode_query(None);
            self.stop_review();
            self.stop_following_voice();
            self.published_mode.set(None);
            if let Some((Some(thread_mgr), _)) = &taken {
                self.remove_indicator(thread_mgr);
            }
            // 起動していなかった(Activate が呼ばれていない)ときは、何もログに書かない
            let was_active = matches!(taken, Some((Some(_), _)));
            if let Some((Some(thread_mgr), client_id)) = taken
                && let Ok(keystroke) = thread_mgr.cast::<ITfKeystrokeMgr>()
            {
                preserved_keys::unpreserve(&keystroke);
                self.voice_decided.set(None);
                if let Some(vk) = self.voice_reserved.take() {
                    preserved_keys::unpreserve_voice(&keystroke, vk);
                }
                let _ = call!(keystroke.UnadviseKeyEventSink(client_id));
            }
            if let Ok(mut composition) = self.composition.try_borrow_mut() {
                *composition = None;
            }
            self.with_candidate_window(CandidateWindow::destroy);
            if let Ok(mut overlay) = self.review_overlay.try_borrow_mut() {
                overlay.destroy();
            }
            self.stop_watching_layout();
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
            let target_atom = call!(categories.RegisterGUID(&GUID_DISPLAY_ATTRIBUTE_TARGET))?;

            let sink: ITfKeyEventSink = self.to_interface();
            let keystroke: ITfKeystrokeMgr = thread_mgr.cast()?;
            call!(keystroke.AdviseKeyEventSink(tid, &sink, true))?;
            preserved_keys::preserve(&keystroke, tid);

            self.with_state(|s| {
                s.thread_mgr = Some(thread_mgr.clone());
                s.client_id = tid;
                s.input_atom = atom;
                s.converted_atom = converted_atom;
                s.target_atom = target_atom;
                // つなぎ直しの記録を消す。サーバーには、最初のキーのときにつなぐ
                s.backend.activate();
            });
            // 組み込みの一覧のモードで、すぐに出す。利用者の一覧による違いは、答えが届いたら直す
            self.add_indicator(&thread_mgr);
            self.published_mode.set(None);
            self.show_mode();
            self.ask_mode();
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
            if !fforeground.as_bool() {
                self.with_candidate_window(CandidateWindow::hide);
                self.stop_review();
            }
            if !fforeground.as_bool() && composing {
                self.reset();
            }
            // 設定画面で始めるキーを変えて、戻ってきたことがある
            if fforeground.as_bool() && self.is_active() {
                self.ask_mode();
            }
            Ok(())
        })
    }

    fn OnTestKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        guarded("OnTestKeyDown", || {
            let Some(event) = self.key_event(wparam, lparam) else {
                return Ok(BOOL::from(false));
            };
            if pic.as_ref().is_some_and(keyboard_disabled) {
                self.stop_review();
                return Ok(BOOL::from(false));
            }
            // 「もしかして」を出している間の Tab は、受け取って選ぶ(印は、OnKeyDown で選ぶまで残す)
            if is_plain_tab(&event) && self.offered_suggestion().is_some() {
                return Ok(BOOL::from(true));
            }
            // 手が動いた。止まってからの知らせは、待ち直す
            self.stop_review();
            let eaten = self
                .with_state(|s| s.backend.test_key(&event))
                .unwrap_or(false);
            // つなぎ直して、モードが変わることがある
            self.show_mode();
            // アプリに渡すキーでも、出したままの知らせは消す(音声入力の間は、様子を出し続ける)
            let dictating = self
                .with_state(|s| s.backend.is_dictating())
                .unwrap_or(false);
            if !eaten && !dictating && self.notice_shown.replace(false) {
                self.with_candidate_window(CandidateWindow::hide);
            }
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
            let suggestion = is_plain_tab(&event)
                .then(|| self.offered_suggestion())
                .flatten();
            self.stop_review();
            if pic.as_ref().is_some_and(keyboard_disabled) {
                // 入力中の文字が、前の入力欄に残っていれば、こちらの状態は捨てる(画面の文字は、残る)
                if self.composition.try_borrow().is_ok_and(|c| c.is_some()) {
                    self.reset();
                }
                return Ok(BOOL::from(false));
            }
            match suggestion {
                // Tab の 1 回目: 「もしかして」を選ぶ。選べなければ、ふつうの Tab
                Some(suggestion) => self.handle_with(pic, &event, |b| {
                    Some(
                        b.accept_suggestion(&suggestion)
                            .unwrap_or_else(|| b.send_key(&event)),
                    )
                }),
                None => self.handle_key(pic, &event),
            }
        })
    }

    fn OnKeyUp(&self, _pic: Ref<ITfContext>, _wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn OnPreservedKey(&self, pic: Ref<ITfContext>, rguid: *const GUID) -> Result<BOOL> {
        guarded("OnPreservedKey", || {
            // SAFETY: TSF が渡す GUID のポインタ。null なら `None`
            let guid = unsafe { rguid.as_ref() };
            if guid == Some(&GUID_KEY_VOICE) {
                return self.voice_key(pic);
            }
            let Some(action) = guid.and_then(preserved_keys::action) else {
                return Ok(BOOL::from(false));
            };
            if !self.is_active() {
                return Ok(BOOL::from(false));
            }
            self.stop_review();
            let event = KeyEvent::new(Key::ToggleMode);
            match action.target() {
                None => self.handle_key(pic, &event),
                // ひらがな・英数など: すでにそのモードなら、キーを受け取って、何もしない
                Some(target) => self.handle_with(pic, &event, |b| b.send_mode_key(target)),
            }
        })
    }
}

impl TextService_Impl {
    /// 予約した、音声入力を始めるキー。ふつうのキーと同じ道(`OnTestKeyDown`・`OnKeyDown`)で処理する。
    fn voice_key(&self, pic: Ref<ITfContext>) -> Result<BOOL> {
        let Some(vk) = self.voice_reserved.get().filter(|_| self.is_active()) else {
            return Ok(BOOL::from(false));
        };
        // 文字を打つ所がなければ、始めない
        if pic.as_ref().is_none_or(keyboard_disabled) {
            return Ok(BOOL::from(false));
        }
        self.stop_review();
        let event = keys::ctrl_alt_event(vk);
        let eaten = self
            .with_state(|s| s.backend.test_key(&event))
            .unwrap_or(false);
        if !eaten {
            return Ok(BOOL::from(false));
        }
        self.handle_key(pic, &event)
    }

    /// キーを処理して、画面に反映する。受け取ったら `true`。
    fn handle_key(&self, pic: Ref<ITfContext>, event: &KeyEvent) -> Result<BOOL> {
        self.handle_with(pic, event, |b| Some(b.send_key(event)))
    }

    /// `send` で `Backend` にキーを渡して、画面に反映する。`send` が `None` なら、何もせずに受け取る(`true`)。
    /// `event` は、ログに書く種類と、学習しない場所かを決めるのに使う。
    fn handle_with(
        &self,
        pic: Ref<ITfContext>,
        event: &KeyEvent,
        send: impl FnOnce(&mut Backend<PipeConnector>) -> Option<Output>,
    ) -> Result<BOOL> {
        if self.notice_shown.replace(false) {
            self.with_candidate_window(CandidateWindow::hide);
        }
        if let Ok(context) = pic.ok() {
            let no_learning = self.no_learning_in(context);
            self.with_state(|s| s.backend.set_no_learning(no_learning));
        }
        let Some(out) = self.with_state(|s| send(&mut s.backend)) else {
            return Ok(BOOL::from(false));
        };
        self.show_mode();
        let Some(out) = out else {
            return Ok(BOOL::from(true));
        };
        let popup = self.with_state(|s| s.backend.take_mode_popup()).flatten();
        if !out.consumed {
            return Ok(BOOL::from(false));
        }
        let context = pic.ok()?.clone();
        if let Err(e) = self.apply(context.clone(), out) {
            // 失敗したときは、入力中の状態を捨てて、次のキーからやり直せるようにする
            // 打った文字は、ログに残さない(パスワードなどが入りうる)
            let key = match event.key {
                Key::Char(_) => "a character",
                _ => "a control key",
            };
            log!("handling a key failed ({key}): {e}");
            self.reset();
        } else {
            self.schedule_review(&context);
            let delay = self
                .with_state(|s| s.backend.take_correct_delay())
                .flatten();
            if let Some(delay) = delay {
                self.schedule_correction(&context, delay, self.review_key.get());
            }
            self.follow_voice(&context);
        }
        if let Some((mode, look)) = popup
            && !keyboard_disabled(&context)
        {
            self.show_mode_popup(&context, mode, &look);
        }
        Ok(BOOL::from(true))
    }

    /// 最後の答えに、知らせを聞くまでの時間が付いていたら、タイマーを掛ける(打鍵の処理の中では、サーバーに聞かない)。
    fn schedule_review(&self, context: &ITfContext) {
        let Some(delay) = self.with_state(|s| s.backend.take_review_delay()).flatten() else {
            return;
        };
        let Ok(mut slot) = self.review_context.try_borrow_mut() else {
            return;
        };
        *slot = Some(context.clone());
        drop(slot);
        let service = self.to_object();
        let key = self.review_key.get();
        review_timer::arm(Use::Review, delay, move || service.run_review(key));
    }

    /// `delay_ms` のあとに、少し遅れて出る補正を、サーバーに聞く。そのあとキーが来たら、聞かない(`stop_review` が止める)。
    fn schedule_correction(&self, context: &ITfContext, delay_ms: u32, key: u64) {
        let service = self.to_object();
        let context = context.clone();
        review_timer::arm(Use::Correct, delay_ms, move || {
            service.run_correction(context, key)
        });
    }

    /// 補正ができていれば、画面の変換を差し替える。まだなら、また待つ。
    fn run_correction(&self, context: ITfContext, key: u64) {
        if !self.is_active() || self.review_key.get() != key {
            return;
        }
        match self.with_state(|s| s.backend.correct()) {
            Some(Corrected::Retry(delay)) => self.schedule_correction(&context, delay, key),
            Some(Corrected::Shown(out)) => {
                if let Err(e) = self.show_correction(context, out, key) {
                    log!("showing the correction failed: {e}");
                    self.reset();
                }
            }
            Some(Corrected::Nothing) | None => {}
        }
    }

    /// 補正で変わった内容を、画面に出す。キーの処理の外なので、アプリの都合で後回しになることがある。
    /// 後回しの間にキーが来たら、書かない(そのキーの答えが、全体を書き直す)。
    fn show_correction(&self, context: ITfContext, out: Output, key: u64) -> Result<()> {
        let Some(preedit) = out.preedit else {
            return Ok(());
        };
        let Some(client_id) = self.with_state(|s| s.client_id) else {
            return Ok(());
        };
        let Some((shown, after)) = self.prepare(preedit) else {
            return Ok(());
        };
        let sink: ITfCompositionSink = self.to_interface();
        let composition = Rc::clone(&self.composition);
        let service = self.to_object();
        let inner = context.clone();
        run_edit_session(&context, client_id, TF_ES_ASYNCDONTCARE, move |ec| {
            // コンポジションがなくなっていたら、新しくは始めない
            if service.review_key.get() != key || composition.borrow().is_none() {
                return Ok(());
            }
            match write_preedit(&inner, ec, &sink, &composition, shown) {
                Ok(()) => service.after_preedit(&inner, after),
                Err(e) => {
                    log!("writing the correction failed: {e}");
                    service.reset();
                }
            }
            Ok(())
        })
    }

    /// 音声入力の様子を聞くタイマーを掛ける(続いていなければ、止める)。キーを処理するたびに呼ぶ。
    fn follow_voice(&self, context: &ITfContext) {
        let delay = self
            .with_state(|s| s.backend.voice().and_then(|v| v.poll_after_ms))
            .flatten();
        let Some(delay) = delay else {
            self.stop_following_voice();
            return;
        };
        if self.voice_home.try_borrow().is_ok_and(|h| h.is_none()) {
            let field = self.focused_field();
            if let Ok(mut home) = self.voice_home.try_borrow_mut() {
                *home = field;
            }
        }
        let service = self.to_object();
        let context = context.clone();
        review_timer::arm(Use::Voice, delay, move || service.run_voice(context));
    }

    /// 音声入力の、ここまでの文を聞いて、変わっていれば画面に出す。
    /// ほかの入力欄やアプリに移っていたら、録音をやめる(出ている文字は、そのまま残る)。
    fn run_voice(&self, context: ITfContext) {
        if !self.is_active() {
            return;
        }
        if !self.voice_may_continue(&context) {
            log!("voice input stopped: another window or field is in use");
            self.reset();
            return;
        }
        let out = self.with_state(|s| s.backend.poll_voice()).flatten();
        if let Some(out) = out {
            if let Err(e) = self.show_voice(&context, out) {
                log!("showing the voice input failed: {e}");
                self.reset();
                return;
            }
        } else if !self
            .with_state(|s| s.backend.is_dictating())
            .unwrap_or(false)
        {
            // サーバーが使えなくなった
            self.with_candidate_window(CandidateWindow::hide);
        }
        self.follow_voice(&context);
    }

    /// 音声入力を始めた入力欄が、まだ使われているか。
    fn voice_may_continue(&self, context: &ITfContext) -> bool {
        let field = self.focused_field();
        let home = self.voice_home.try_borrow().ok().and_then(|h| h.clone());
        if field.is_none() || field != home || keyboard_disabled(context) {
            return false;
        }
        match (in_front(context), self.voice_waits_front.get()) {
            (Some(false), None) => false,
            // メニューを閉じた直後は、タスクバーが手前のことがある
            (Some(false), Some(since)) => since.elapsed() < VOICE_FRONT_LIMIT,
            _ => {
                self.voice_waits_front.set(None);
                true
            }
        }
    }

    /// 音声入力の答えを、画面に出す。キーの処理の外なので、アプリの都合で後回しになることがある。
    /// 後回しの間にキーが来たら、書かない(そのキーの答えが、全体を書き直す)。確定だけは、必ず書く。
    fn show_voice(&self, context: &ITfContext, out: Output) -> Result<()> {
        let Some(client_id) = self.with_state(|s| s.client_id) else {
            return Ok(());
        };
        let composition = Rc::clone(&self.composition);
        let Some(preedit) = out.preedit else {
            let message = self
                .with_state(|s| s.backend.voice().map(|v| v.message.clone()))
                .flatten();
            if out.committed.is_some() || self.composition.try_borrow().is_ok_and(|c| c.is_some()) {
                finish_composition(
                    context.clone(),
                    client_id,
                    composition,
                    out.committed,
                    TF_ES_ASYNCDONTCARE,
                    None,
                )?;
            }
            match message {
                // 出ている窓の場所のまま、言葉だけを変える
                Some(message) => {
                    self.show_small_window(&message, Style::Notice, &WindowLook::default(), None)
                }
                None => self.with_candidate_window(CandidateWindow::hide),
            }
            return Ok(());
        };
        let Some((shown, after)) = self.prepare(preedit) else {
            return Ok(());
        };
        let sink: ITfCompositionSink = self.to_interface();
        let service = self.to_object();
        let inner = context.clone();
        let key = self.review_key.get();
        run_edit_session(context, client_id, TF_ES_ASYNCDONTCARE, move |ec| {
            if service.review_key.get() != key {
                return Ok(());
            }
            match write_preedit(&inner, ec, &sink, &composition, shown) {
                Ok(()) => service.after_preedit(&inner, after),
                Err(e) => {
                    log!("writing the voice input failed: {e}");
                    service.reset();
                }
            }
            Ok(())
        })
    }

    /// 音声入力をしているか。設定がオフ・サーバーが使えないなら `None`(メニューに、項目を出さない)。
    pub(crate) fn voice_state(&self) -> Option<bool> {
        if !self.is_active() {
            return None;
        }
        self.with_state(|s| {
            let dictating = s.backend.is_dictating();
            (dictating || s.backend.voice_enabled()).then_some(dictating)
        })
        .flatten()
    }

    /// タスクバーのメニューから、音声入力を始める・話し終わりにする。
    pub(crate) fn toggle_voice(&self) {
        let Some((thread_mgr, client_id)) = self
            .with_state(|s| s.thread_mgr.clone().map(|t| (t, s.client_id)))
            .flatten()
        else {
            return;
        };
        let context = call!(thread_mgr.GetFocus()).and_then(|document| call!(document.GetTop()));
        let Ok(context) = context else {
            return;
        };
        if keyboard_disabled(&context) {
            return;
        }
        self.stop_review();
        let service = self.to_object();
        let inner = context.clone();
        // キーの処理の外では、同期の読み取りを断るアプリがある。読めたところで始める
        let session = EditSession::create(move |ec| {
            let private = input_scope::is_private_field(&inner, ec).unwrap_or(false);
            let anchor = caret_position(&inner, ec).ok().flatten();
            service.toggle_voice_in(&inner, private, anchor);
            Ok(())
        });
        let asked = call!(context.RequestEditSession(
            client_id,
            &session,
            TF_ES_ASYNCDONTCARE | TF_ES_READ
        ))
        .and_then(|hr| hr.ok());
        if let Err(e) = asked {
            log!("could not start the voice input from the menu: {e}");
        }
    }

    fn toggle_voice_in(&self, context: &ITfContext, private: bool, anchor: Option<Anchor>) {
        self.voice_waits_front.set(Some(Instant::now()));
        let Some(out) = self
            .with_state(|s| s.backend.toggle_voice(private))
            .flatten()
        else {
            return;
        };
        let empty = out.preedit.is_none();
        if let Err(e) = self.show_voice(context, out) {
            log!("showing the voice input failed: {e}");
            self.reset();
            return;
        }
        let message = self
            .with_state(|s| s.backend.voice().map(|v| v.message.clone()))
            .flatten();
        if let Some(message) = message.filter(|_| empty) {
            self.show_notice(&message, anchor);
        }
        self.follow_voice(context);
    }

    /// 手が止まった: サーバーに、間違っていそうな文節を聞いて、その真下に印の窓を重ねる。
    /// `key` は、タイマーを掛けたときの番号(そのあとキーが来ていたら、何もしない)。
    fn run_review(&self, key: u64) {
        if !self.is_active() || self.review_key.get() != key {
            return;
        }
        let Some(context) = self
            .review_context
            .try_borrow_mut()
            .ok()
            .and_then(|mut c| c.take())
        else {
            return;
        };
        let Some(Some(found)) = self.with_state(|s| s.backend.review()) else {
            return;
        };
        // 印ごとに、文字ごとの範囲(先頭からの UTF-16 の位置)
        let marks: Vec<Vec<(i32, i32)>> = found
            .marks
            .iter()
            .filter(|m| m.len > 0)
            .map(|m| {
                (m.start..m.start.saturating_add(m.len))
                    .map(|i| {
                        (
                            utf16_offset(&found.text, i),
                            utf16_offset(&found.text, i + 1),
                        )
                    })
                    .filter(|(start, end)| end > start)
                    .collect::<Vec<_>>()
            })
            .filter(|chars| !chars.is_empty())
            .collect();
        if marks.is_empty() {
            return;
        }
        // 「もしかして」は 1 つ(印のうち、最初に相手が付いたもの)
        let suggestion = found.marks.iter().find_map(|m| m.suggestion.clone());
        if let Ok(mut marked) = self.review_marked.try_borrow_mut() {
            *marked = Some(Marked {
                context,
                marks,
                owner: None,
                suggestion,
                offered: false,
            });
        }
        self.measure_review(key);
    }

    /// 印の所の、画面の上の位置を読んで、印の窓を出す(動いていれば、動かす)。読めなければ、隠す。
    /// アプリの都合で、読むのが後回しになることがある(そのときは、読めたときに出す)。
    fn measure_review(&self, key: u64) {
        let Some((context, marks)) = self
            .review_marked
            .try_borrow()
            .ok()
            .and_then(|m| m.as_ref().map(|m| (m.context.clone(), m.marks.clone())))
        else {
            return;
        };
        let Some(client_id) = self.with_state(|s| s.client_id) else {
            return;
        };
        let composition = Rc::clone(&self.composition);
        let service = self.to_object();
        let inner = context.clone();
        let session = EditSession::create(move |ec| {
            // 後回しにされ、そのあいだにキーが来ていたら、何もしない(画面の文字が変わっている)
            if service.review_key.get() != key {
                return Ok(());
            }
            let found = composition
                .borrow()
                .clone()
                .and_then(|c| call!(c.GetRange()).ok())
                .and_then(|range| mark_segments(&inner, ec, &range, &marks));
            service.place_review(key, found);
            Ok(())
        });
        let asked = call!(context.RequestEditSession(
            client_id,
            &session,
            TF_ES_ASYNCDONTCARE | TF_ES_READ
        ))
        .and_then(|hr| hr.ok());
        if let Err(e) = asked {
            log!("could not read the review mark position: {e}");
            self.hide_review();
        }
    }

    /// 読んだ位置に、印の窓を出す。位置が分からなければ、隠す(代わりの位置には出さない)。
    fn place_review(&self, key: u64, found: Option<MarkPlace>) {
        if self.review_key.get() != key {
            return;
        }
        let Some(MarkPlace {
            segments,
            owner,
            area,
        }) = found.filter(|p| !p.segments.is_empty())
        else {
            self.hide_review();
            return;
        };
        let shown = self
            .review_overlay
            .try_borrow_mut()
            .map(|mut overlay| overlay.show(&segments, owner));
        match shown {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if !self.review_error_logged.replace(true) {
                    log!("could not show the review marks: {e}");
                }
                self.hide_review();
                return;
            }
            Err(_) => return,
        }
        let offer = match self.review_marked.try_borrow_mut() {
            Ok(mut marked) => marked.as_mut().and_then(|marked| {
                marked.owner = owner;
                // 「もしかして」は、印を初めて出せたときに 1 回だけ足す(読み直しのたびには、足さない)
                (!marked.offered)
                    .then(|| marked.suggestion.as_ref().map(|s| s.text.clone()))
                    .flatten()
            }),
            Err(_) => None,
        };
        if let Some(text) = offer {
            let offered = self.offer_suggestion(&text, area, owner);
            if let Ok(mut marked) = self.review_marked.try_borrow_mut()
                && let Some(marked) = marked.as_mut()
            {
                // 出せなくても、もう一度は試さない(印だけを出す)
                marked.offered = offered;
                if !offered {
                    marked.suggestion = None;
                }
            }
        }
        // 出している間は、スクロールや窓の移動に合わせて、ときどき読み直す
        let service = self.to_object();
        review_timer::arm(Use::Review, REVIEW_TRACK_MS, move || {
            service.track_review(key)
        });
    }

    /// 出している印を見直す。アプリが手前でなくなったら隠し、そうでなければ、位置を読み直す。
    fn track_review(&self, key: u64) {
        if self.review_key.get() != key
            || !self.review_overlay.try_borrow().is_ok_and(|o| o.is_shown())
        {
            return;
        }
        let owner = self
            .review_marked
            .try_borrow()
            .ok()
            .and_then(|m| m.as_ref().and_then(|m| m.owner));
        if let Some(owner) = owner
            && !is_foreground(owner)
        {
            self.hide_review();
            return;
        }
        self.measure_review(key);
    }

    /// この入力欄が、学習しない場所(パスワード欄など)か。入力を始めるときに調べて、入力中は使い回す
    /// (打つたびに編集セッションを頼まない)。読めなかったときは、学習する。
    fn no_learning_in(&self, context: &ITfContext) -> bool {
        let composing = self
            .state
            .try_borrow()
            .is_ok_and(|s| s.backend.is_composing());
        if composing && let Some(cached) = self.learning_off.get() {
            return cached;
        }
        let client_id = self.with_state(|s| s.client_id).unwrap_or(0);
        let found = match read_private_field(context, client_id) {
            Ok(found) => found,
            Err(e) => {
                if !self.scope_error_logged.replace(true) {
                    log!("could not read the input scope: {e}");
                }
                false
            }
        };
        self.learning_off.set(Some(found));
        found
    }

    /// サーバーに、最初のモードを聞く(待たない)。
    fn ask_mode(&self) {
        let service = self.to_object();
        let table = romaji_table();
        let app = app_modes::exe_app_id(&exe_name());
        let query = mode_query::start(
            move || backend::ask_initial_mode(PipeConnector, table, Some(app)),
            move |asked| service.adopt(asked),
        );
        self.set_mode_query(query);
    }

    fn set_mode_query(&self, query: Option<ModeQuery>) {
        let old = self
            .mode_query
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| std::mem::replace(&mut *slot, query));
        // 借りていない状態で捨てる(捨てると、このオブジェクトへの参照も手放す)
        drop(old);
    }

    fn adopt(&self, asked: Asked) {
        if self.is_active() {
            self.with_state(|s| {
                s.backend.adopt_initial_mode(asked.mode);
                s.backend.set_voice_vk(asked.voice_vk);
            });
            // 同じキーでも、キーボードの配列が変わっていることがある
            self.voice_decided.set(None);
            self.show_mode();
        }
    }

    /// 音声入力を始める Ctrl+Alt つきのキーを、サーバーから聞いたとおりに予約し直す。変わらなければ、何もしない。
    /// Ctrl+Alt で文字を打つ配列(AltGr)では、文字を打つほうを先にして、予約しない。
    fn reserve_voice_key(&self) {
        let Some((thread_mgr, client_id, vk)) = self
            .with_state(|s| {
                let vk = s.backend.voice_vk();
                s.thread_mgr.clone().map(|t| (t, s.client_id, vk))
            })
            .flatten()
        else {
            return;
        };
        if self.voice_decided.replace(Some(vk)) == Some(vk) {
            return;
        }
        // 設定画面では、始めるキーを押して決めるので、押されたキーを取らない
        let wanted = vk.filter(|vk| {
            !exe_name().eq_ignore_ascii_case("kinamoci-settings.exe")
                && !keys::ctrl_alt_types_text(*vk)
        });
        let reserved = self.voice_reserved.get();
        if wanted == reserved {
            return;
        }
        let Ok(keystroke) = thread_mgr.cast::<ITfKeystrokeMgr>() else {
            return;
        };
        if let Some(old) = reserved {
            preserved_keys::unpreserve_voice(&keystroke, old);
        }
        let new = wanted.filter(|vk| preserved_keys::preserve_voice(&keystroke, client_id, *vk));
        self.voice_reserved.set(new);
    }

    fn add_indicator(&self, thread_mgr: &ITfThreadMgr) {
        let mode = self.mode();
        // 出せなくても、入力は続ける
        let _ = guarded("the mode indicator", || {
            match lang_bar::add(thread_mgr, self.to_object(), mode) {
                Ok(button) => {
                    if let Ok(mut indicator) = self.indicator.try_borrow_mut() {
                        *indicator = Some(button);
                    }
                }
                Err(e) => log!("could not add the mode indicator: {e}"),
            }
            Ok(())
        });
    }

    fn remove_indicator(&self, thread_mgr: &ITfThreadMgr) {
        let button = self
            .indicator
            .try_borrow_mut()
            .ok()
            .and_then(|mut b| b.take());
        if let Some(button) = button {
            lang_bar::remove(thread_mgr, &button);
        }
    }

    fn mode(&self) -> Mode {
        self.with_state(|s| s.backend.mode()).unwrap_or_default()
    }

    /// いまの入力モードを、タスクバーの表示と、Windows に反映する。
    fn show_mode(&self) {
        self.reserve_voice_key();
        let mode = self.mode();
        self.publish_mode(mode);
        let button = self.indicator.try_borrow().ok().and_then(|b| b.clone());
        if let Some(button) = button {
            button.set_mode(mode);
        }
    }

    fn publish_mode(&self, mode: Mode) {
        // 書くと、ほかの部品がその場で呼ばれる。状態を借りたまま書かない
        let Some((thread_mgr, client_id)) = self
            .with_state(|s| s.thread_mgr.clone().map(|t| (t, s.client_id)))
            .flatten()
        else {
            return;
        };
        if self.published_mode.replace(Some(mode)) == Some(mode) {
            return;
        }
        // 伝えられなくても、入力は続ける
        if let Err(e) = input_mode::publish(&thread_mgr, client_id, mode) {
            log!("could not tell Windows the input mode: {e}");
        }
    }

    /// タスクバーの表示から、入力モードを切り替える(半角/全角キーと同じ。入力中なら、先に確定する)。
    pub(crate) fn toggle_mode(&self) {
        if !self.is_active() {
            return;
        }
        let event = KeyEvent::new(Key::ToggleMode);
        let Some((out, client_id, thread_mgr)) = self
            .with_state(|s| {
                let out = s.backend.send_key(&event);
                s.thread_mgr.clone().map(|t| (out, s.client_id, t))
            })
            .flatten()
        else {
            return;
        };
        self.show_mode();
        self.with_candidate_window(CandidateWindow::hide);
        let composing = self.composition.try_borrow().is_ok_and(|c| c.is_some());
        if out.committed.is_none() && !composing {
            return;
        }
        let context = call!(thread_mgr.GetFocus()).and_then(|document| call!(document.GetTop()));
        let result = context.and_then(|context| {
            finish_composition(
                context,
                client_id,
                Rc::clone(&self.composition),
                out.committed,
                TF_ES_ASYNCDONTCARE,
                None,
            )
        });
        if let Err(e) = result {
            log!("switching the mode from the indicator failed: {e}");
            self.reset();
        }
    }

    /// メニューで選んだ入力モードにする。
    pub(crate) fn choose_mode(&self, mode: Mode) {
        if self.mode() != mode {
            self.toggle_mode();
        }
    }

    /// `Backend` が返した内容を、画面に反映する。確定した文字を先に入れて、そのあと、入力中の文字を出す。
    fn apply(&self, context: ITfContext, out: Output) -> Result<()> {
        let Some(client_id) = self.with_state(|s| s.client_id) else {
            return Ok(());
        };
        let composition = Rc::clone(&self.composition);
        let candidates = self
            .with_state(|s| s.backend.candidates().cloned())
            .flatten();
        // 候補がなくなったら、文字を書き換える前に閉じる(書き換えに失敗しても、窓が残らないように)
        if candidates.is_none() {
            self.with_candidate_window(CandidateWindow::hide);
        }
        let voice = self
            .with_state(|s| s.backend.voice().map(|v| v.message.clone()))
            .flatten();
        let Some(preedit) = out.preedit else {
            // 知らせは、入力中の文字に付けて出すもの。なければ、捨てる
            self.with_state(|s| s.backend.take_message());
            // 入力中の文字がない: 確定する(または、あれば消す)
            let notice = out.notice == Some(Notice::EngineNotReady);
            let anchor = Rc::new(Cell::new(None));
            finish_composition(
                context.clone(),
                client_id,
                composition,
                out.committed,
                TF_ES_SYNC,
                notice.then(|| Rc::clone(&anchor)),
            )?;
            if notice {
                self.show_notice("準備中です", anchor.get());
            }
            if let Some(voice) = voice {
                // まだ文がない。カーソルのそばに、様子だけを出す
                self.show_notice(&voice, caret_anchor(&context, client_id));
            }
            return Ok(());
        };
        if out.committed.is_some() {
            finish_composition(
                context.clone(),
                client_id,
                Rc::clone(&composition),
                out.committed,
                TF_ES_SYNC,
                None,
            )?;
        }
        let Some((shown, after)) = self.prepare(preedit) else {
            return Ok(());
        };
        let sink: ITfCompositionSink = self.to_interface();
        show_preedit(context.clone(), client_id, sink, composition, shown)?;
        self.after_preedit(&context, after);
        Ok(())
    }

    /// 入力中の文字を書くのに要るものと、書いたあとに候補の窓を出すのに要るもの。
    fn prepare(&self, preedit: Preedit) -> Option<(Shown, AfterPreedit)> {
        let (input_atom, converted_atom, target_atom) =
            self.with_state(|s| (s.input_atom, s.converted_atom, s.target_atom))?;
        let candidates = self
            .with_state(|s| s.backend.candidates().cloned())
            .flatten();
        let message = self.with_state(|s| s.backend.take_message()).flatten();
        let voice = self
            .with_state(|s| s.backend.voice().map(|v| v.message.clone()))
            .flatten();
        let anchor = Rc::new(Cell::new(None));
        let atom = match preedit.state {
            PreeditState::Input => input_atom,
            PreeditState::Converting => converted_atom,
        };
        // 長さがなければ、入力中の文字の全体を、窓の位置にする
        let clause = candidates
            .as_ref()
            .filter(|c| c.clause_len > 0)
            .map(|c| Clause {
                start: utf16_offset(&preedit.text, c.clause_start),
                end: utf16_offset(&preedit.text, c.clause_start.saturating_add(c.clause_len)),
                atom: (c.kind == CandidatesKind::Conversion).then_some(target_atom),
            });
        let shown = Shown {
            clause,
            anchor: (candidates.is_some() || message.is_some() || voice.is_some())
                .then(|| Rc::clone(&anchor)),
            text: preedit.text,
            cursor: preedit.cursor,
            atom,
        };
        Some((
            shown,
            AfterPreedit {
                candidates,
                message,
                voice,
                clause,
                anchor,
            },
        ))
    }

    /// 入力中の文字を書いたあと: 候補の窓か、知らせを出す。
    fn after_preedit(&self, context: &ITfContext, after: AfterPreedit) {
        let AfterPreedit {
            candidates,
            message,
            voice,
            clause,
            anchor,
        } = after;
        // 代わりの位置に出したときは、レイアウトが決まってから、読み直す
        let waiting = anchor.get().is_some_and(|a| !a.exact);
        if let Ok(mut relocate) = self.relocate.try_borrow_mut() {
            *relocate = match (&candidates, waiting) {
                (Some(candidates), true) => Some(Relocate {
                    context: context.clone(),
                    candidates: candidates.clone(),
                    message,
                    clause,
                }),
                _ => None,
            };
        }
        if waiting && candidates.is_some() {
            self.watch_layout(context);
        }
        if let Some(candidates) = candidates {
            self.show_candidates(&candidates, anchor.get(), message);
        } else if let Some(message) = message {
            self.show_notice(message, anchor.get());
        } else if let Some(voice) = voice {
            self.show_notice(&voice, anchor.get());
        }
    }

    /// この入力欄のレイアウトが変わったら、知らせてもらう(すでに別の入力欄を聞いていたら、そちらはやめる)。
    fn watch_layout(&self, context: &ITfContext) {
        let Ok(mut advise) = self.layout_advise.try_borrow_mut() else {
            return;
        };
        if advise
            .as_ref()
            .is_some_and(|(held, _)| held.as_raw() == context.as_raw())
        {
            return;
        }
        if let Some((old, cookie)) = advise.take()
            && let Ok(source) = old.cast::<ITfSource>()
        {
            // SAFETY: 登録したときの番号を、そのまま返す
            let _ = unsafe { source.UnadviseSink(cookie) };
        }
        let sink: ITfTextLayoutSink = self.to_interface();
        let registered = context.cast::<ITfSource>().and_then(|source| {
            // SAFETY: GUID は有効な参照。`sink` は、いま生きている
            unsafe { source.AdviseSink(&ITfTextLayoutSink::IID, &sink) }
        });
        match registered {
            Ok(cookie) => *advise = Some((context.clone(), cookie)),
            Err(e) => log!("cannot listen to layout changes: {e}"),
        }
    }

    /// レイアウトの変化を聞くのをやめる。
    fn stop_watching_layout(&self) {
        if let Ok(mut relocate) = self.relocate.try_borrow_mut() {
            *relocate = None;
        }
        if let Ok(mut advise) = self.layout_advise.try_borrow_mut()
            && let Some((context, cookie)) = advise.take()
            && let Ok(source) = context.cast::<ITfSource>()
        {
            // SAFETY: 登録したときの番号を、そのまま返す
            let _ = unsafe { source.UnadviseSink(cookie) };
        }
    }

    /// レイアウトが決まったあと、候補の窓を、アプリの答えの位置に動かす。
    fn relocate_candidates(&self) {
        let Some((context, candidates, message, clause)) =
            self.relocate.try_borrow().ok().and_then(|r| {
                r.as_ref()
                    .map(|r| (r.context.clone(), r.candidates.clone(), r.message, r.clause))
            })
        else {
            return;
        };
        let Some(composition) = self.composition.try_borrow().ok().and_then(|c| c.clone()) else {
            return;
        };
        let Some(client_id) = self.with_state(|s| s.client_id) else {
            return;
        };
        let found = Rc::new(Cell::new(None));
        let out = Rc::clone(&found);
        let inner = context.clone();
        let session = EditSession::create(move |ec| {
            let range = call!(composition.GetRange())?;
            let part = clause.and_then(|c| sub_range(ec, &range, c.start, c.end).ok());
            out.set(text_position(&inner, ec, part.as_ref().unwrap_or(&range)));
            Ok(())
        });
        let asked = call!(context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ))
            .and_then(|hr| hr.ok());
        let anchor = found.get().filter(|a| a.exact);
        if !self.relocate_logged.replace(true) {
            log!(
                "layout changed: {}",
                match (&asked, &anchor) {
                    (Err(e), _) => format!("cannot read the position ({e})"),
                    (Ok(()), Some(_)) => "moved the candidate window".to_string(),
                    (Ok(()), None) => "the position is still unknown".to_string(),
                }
            );
        }
        let Some(anchor) = anchor else {
            return;
        };
        if let Ok(mut relocate) = self.relocate.try_borrow_mut() {
            *relocate = None;
        }
        self.show_candidates(&candidates, Some(anchor), message);
    }

    /// 入力モードを切り替えたことを、カーソルのそばに短く出す。位置が分からなければ、出さない。
    fn show_mode_popup(&self, context: &ITfContext, mode: Mode, look: &WindowLook) {
        let Some(client_id) = self.with_state(|s| s.client_id) else {
            return;
        };
        let Some(anchor) = caret_anchor(context, client_id) else {
            return;
        };
        let text = match mode {
            Mode::Hiragana => "あ",
            Mode::Direct => "A",
        };
        self.show_small_window(text, Style::Mode, look, Some(anchor));
    }

    /// 短い知らせを、文字のそばに出す(「準備中です」など)。次のキーで消える。位置が分からなければ、出さない。
    fn show_notice(&self, text: &str, anchor: Option<Anchor>) {
        if anchor.is_some() {
            self.show_small_window(text, Style::Notice, &WindowLook::default(), anchor);
        }
    }

    /// `anchor` が `None` なら、出ている窓の中身だけを変える。
    fn show_small_window(
        &self,
        text: &str,
        style: Style,
        look: &WindowLook,
        anchor: Option<Anchor>,
    ) {
        self.with_candidate_window(|window| {
            window.set_note(None);
            let result = window.show(
                &candidate_layout::notice_lines(text),
                None,
                style,
                "",
                look,
                anchor.map(|a| a.rect),
                anchor.and_then(|a| a.owner),
            );
            match result {
                Ok(()) => self.notice_shown.set(true),
                Err(reason) => {
                    log!("candidate window: {reason}");
                    window.hide();
                }
            }
        });
    }

    fn show_candidates(
        &self,
        candidates: &Candidates,
        anchor: Option<Anchor>,
        message: Option<&'static str>,
    ) {
        let (selected, style) = candidate_layout::selection_and_style(candidates);
        if let Some(look) = &candidates.look
            && let Ok(mut last) = self.last_look.try_borrow_mut()
        {
            *last = Some(look.clone());
        }
        self.with_candidate_window(|window| {
            window.set_note(candidate_layout::footer_note(candidates, message));
            let result = window.show(
                &candidates.items,
                selected,
                style,
                &candidates.reading,
                &candidates.look.clone().unwrap_or_default(),
                anchor.map(|a| a.rect),
                anchor.and_then(|a| a.owner),
            );
            if let Err(reason) = result {
                log!("candidate window: {reason}");
                window.hide();
            }
        });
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

impl ITfTextLayoutSink_Impl for TextService_Impl {
    /// アプリの、文字の配置が変わったとき。位置が分からず、代わりの位置に窓を出していたなら、読み直す。
    fn OnLayoutChange(
        &self,
        _pic: Ref<ITfContext>,
        _lcode: TfLayoutCode,
        _pview: Ref<ITfContextView>,
    ) -> Result<()> {
        guarded("OnLayoutChange", || {
            self.relocate_candidates();
            if self.review_marked.try_borrow().is_ok_and(|m| m.is_some()) {
                self.measure_review(self.review_key.get());
            }
            Ok(())
        })
    }
}

impl ITfDisplayAttributeProvider_Impl for TextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        guarded("EnumDisplayAttributeInfo", || {
            Ok(display_attribute::new_enum())
        })
    }

    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        guarded("GetDisplayAttributeInfo", || display_attribute::find(guid))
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

#[cfg(test)]
mod commit_tests {
    //! 実物の TSF と RichEdit(メモ帳の入力欄と同じ部品)で、確定の道を動かす。IME は読み込まないし、登録も要らない。

    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::System::LibraryLoader::LoadLibraryW;
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::TextServices::{
        CLSID_TF_ThreadMgr, GUID_COMPARTMENT_EMPTYCONTEXT, GUID_COMPARTMENT_KEYBOARD_DISABLED,
        ITfCompartmentMgr, ITfThreadMgrEx, TF_TMAE_NOACTIVATETIP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowTextW, MSG, PM_REMOVE,
        PeekMessageW, SendMessageW, SetForegroundWindow, TranslateMessage, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_USER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows::core::w;

    use super::*;

    const EM_SETEDITSTYLE: u32 = WM_USER + 204;
    const SES_USECTF: usize = 0x0001_0000;

    fn pump() {
        let mut message = MSG::default();
        // SAFETY: 自分のスレッドのメッセージを処理する
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// RichEdit(`style` を足せる)を作って、その入力欄で `f` を呼ぶ。TSF が使えない環境(画面がない、など)では `None`。
    fn with_rich_edit<R: Send + 'static>(
        style: WINDOW_STYLE,
        f: impl FnOnce(&ITfContext, u32, HWND) -> R + Send + 'static,
    ) -> Option<R> {
        std::thread::spawn(move || {
            // SAFETY: このスレッドを、このテストだけで使う
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
                LoadLibraryW(w!("msftedit.dll")).ok()?;
                let thread_mgr: ITfThreadMgrEx =
                    CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER).ok()?;
                let mut client_id = 0u32;
                thread_mgr
                    .ActivateEx(&mut client_id, TF_TMAE_NOACTIVATETIP)
                    .ok()?;
                let create = |class, style, parent| {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        class,
                        w!(""),
                        style,
                        0,
                        0,
                        300,
                        100,
                        parent,
                        None,
                        None,
                        None,
                    )
                };
                let parent = create(w!("STATIC"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, None).ok()?;
                let edit = create(
                    w!("RICHEDIT50W"),
                    WS_CHILD | WS_VISIBLE | style,
                    Some(parent),
                )
                .ok()?;
                SendMessageW(
                    edit,
                    EM_SETEDITSTYLE,
                    Some(WPARAM(SES_USECTF)),
                    Some(LPARAM(SES_USECTF as isize)),
                );
                let _ = SetForegroundWindow(parent);
                let _ = SetFocus(Some(edit));
                pump();
                let result = thread_mgr
                    .GetFocus()
                    .and_then(|d| d.GetTop())
                    .ok()
                    .map(|context| f(&context, client_id, edit));
                let _ = DestroyWindow(edit);
                let _ = DestroyWindow(parent);
                let _ = thread_mgr.Deactivate();
                result
            }
        })
        .join()
        .expect("スレッドが落ちない")
    }

    /// コンポジションがないまま `texts` を順に確定して、入力欄の文字を返す。
    fn commit_without_composition(texts: &[&str]) -> Option<String> {
        let texts: Vec<String> = texts.iter().map(|t| t.to_string()).collect();
        with_rich_edit(WINDOW_STYLE(0), move |context, client_id, edit| {
            for text in texts {
                finish_composition(
                    context.clone(),
                    client_id,
                    Rc::new(RefCell::new(None)),
                    Some(text),
                    TF_ES_SYNC,
                    None,
                )
                .expect("確定できる");
                pump();
            }
            let mut buffer = [0u16; 64];
            // SAFETY: `buffer` は、有効な書き込み先
            let length = unsafe { GetWindowTextW(edit, &mut buffer) };
            String::from_utf16_lossy(&buffer[..length as usize])
        })
    }

    #[test]
    fn a_context_marked_as_disabled_does_not_take_keys() {
        let Some(()) = with_rich_edit(WINDOW_STYLE(0), |context, client_id, _| {
            assert!(!keyboard_disabled(context), "ふつうの入力欄は、受け取る");
            // Chromium が、入力欄でない所とパスワード欄に付ける印
            for guid in [
                &GUID_COMPARTMENT_KEYBOARD_DISABLED,
                &GUID_COMPARTMENT_EMPTYCONTEXT,
            ] {
                let manager: ITfCompartmentMgr = context.cast().unwrap();
                // SAFETY: このスレッドの入力欄の印を、書いて戻す
                unsafe {
                    let compartment = manager.GetCompartment(guid).unwrap();
                    compartment
                        .SetValue(client_id, &VARIANT::from(1i32))
                        .unwrap();
                    assert!(keyboard_disabled(context));
                    compartment
                        .SetValue(client_id, &VARIANT::from(0i32))
                        .unwrap();
                    assert!(!keyboard_disabled(context));
                }
            }
        }) else {
            eprintln!("TSF が使えないので、とばす");
            return;
        };
    }

    #[test]
    fn spaces_can_be_committed_without_a_composition() {
        // 全角スペース・半角スペース(Shift+Space で確定する側)・続けて打つ
        let Some(text) = commit_without_composition(&["\u{3000}", " ", "\u{3000}", "\u{3000}"])
        else {
            eprintln!("TSF が使えないので、とばす");
            return;
        };
        assert_eq!(text, "\u{3000} \u{3000}\u{3000}");
    }

    #[test]
    fn the_caret_position_can_be_read_without_changing_the_text() {
        let Some((anchor, length)) = with_rich_edit(WINDOW_STYLE(0), |context, client_id, edit| {
            pump();
            let anchor = caret_anchor(context, client_id).map(|a| a.rect);
            let mut buffer = [0u16; 16];
            // SAFETY: `buffer` は、有効な書き込み先
            let length = unsafe { GetWindowTextW(edit, &mut buffer) };
            (anchor, length)
        }) else {
            eprintln!("TSF が使えないので、とばす");
            return;
        };
        assert_eq!(length, 0, "文字は変えない");
        let anchor = anchor.expect("空の入力欄でも、カーソルの位置が読める");
        assert!(anchor.bottom > anchor.top);
    }
}
