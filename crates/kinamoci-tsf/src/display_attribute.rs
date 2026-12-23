//! 入力中の文字列の見た目(下線)。
//!
//! アプリは、テキストサービスのクラス ID から `ITfDisplayAttributeProvider` を求め、
//! 文字列に付いた「見た目の ID」から、下線の種類や色を知る。
//! ここでは、「入力中(点線)」「変換後(細い実線)」「選んでいる文節(太い実線)」の3つと、
//! 送る前の誤変換の知らせの印(それぞれの状態の上に付ける)の3つを提供する。

use std::cell::Cell;
use std::sync::OnceLock;

use windows::Win32::Foundation::{COLORREF, E_INVALIDARG, E_POINTER, S_FALSE};
use windows::Win32::UI::TextServices::{
    IEnumTfDisplayAttributeInfo, IEnumTfDisplayAttributeInfo_Impl, ITfDisplayAttributeInfo,
    ITfDisplayAttributeInfo_Impl, TF_ATTR_CONVERTED, TF_ATTR_INPUT, TF_ATTR_TARGET_CONVERTED,
    TF_CT_COLORREF, TF_DA_ATTR_INFO, TF_DA_COLOR, TF_DA_COLOR_0, TF_DISPLAYATTRIBUTE, TF_LS_DASH,
    TF_LS_DOT, TF_LS_SOLID, TF_LS_SQUIGGLE,
};
use windows::core::{BSTR, GUID, Result, implement};

use crate::com::{KeepLoaded, guarded};
use crate::guids::{
    GUID_DISPLAY_ATTRIBUTE_CONVERTED, GUID_DISPLAY_ATTRIBUTE_INPUT,
    GUID_DISPLAY_ATTRIBUTE_REVIEW_CONVERTED, GUID_DISPLAY_ATTRIBUTE_REVIEW_INPUT,
    GUID_DISPLAY_ATTRIBUTE_REVIEW_TARGET, GUID_DISPLAY_ATTRIBUTE_TARGET,
};

/// 送る前の誤変換の知らせの印の、見た目の案。赤は使わない(スペルチェックの波線と紛らわしい)。
/// 見比べて決めるまでの試し。決まったら、1 つにする。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewLook {
    /// A: 青の波線
    BlueWave,
    /// B: 青緑の波線
    TealWave,
    /// C: 琥珀の波線
    AmberWave,
    /// D: 青の太い点線
    BlueDots,
    /// E: 紫の太い破線
    PurpleDashes,
    /// F: 薄い黄色の背景(文字は濃い色)と点線
    YellowMarker,
}

impl ReviewLook {
    pub const ALL: [ReviewLook; 6] = [
        ReviewLook::BlueWave,
        ReviewLook::TealWave,
        ReviewLook::AmberWave,
        ReviewLook::BlueDots,
        ReviewLook::PurpleDashes,
        ReviewLook::YellowMarker,
    ];

    /// 案の記号(`A`〜`F`)から。
    pub fn from_letter(letter: char) -> Option<ReviewLook> {
        let at = "ABCDEF".find(letter.to_ascii_uppercase())?;
        Some(ReviewLook::ALL[at])
    }
}

/// いま使う印の見た目。見比べている間は、`%LOCALAPPDATA%\KinaMoci\review-look.txt` の最初の文字(`A`〜`F`)で選ぶ
/// (アプリを開き直すと、効く)。なければ B。
pub fn review_look() -> ReviewLook {
    static LOOK: OnceLock<ReviewLook> = OnceLock::new();
    *LOOK.get_or_init(|| {
        crate::log::app_dir()
            .and_then(|dir| std::fs::read_to_string(dir.join("review-look.txt")).ok())
            .and_then(|text| text.trim().chars().next())
            .and_then(ReviewLook::from_letter)
            .unwrap_or(ReviewLook::TealWave)
    })
}

fn rgb(r: u8, g: u8, b: u8) -> TF_DA_COLOR {
    TF_DA_COLOR {
        r#type: TF_CT_COLORREF,
        Anonymous: TF_DA_COLOR_0 {
            // COLORREF は 0x00BBGGRR
            cr: COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)),
        },
    }
}

/// 印の見た目。`attr` は、下にある状態(打っている途中・変換後・選んでいる文節)。選んでいる文節は、線を太くする。
fn review_attribute(look: ReviewLook, attr: TF_DA_ATTR_INFO) -> TF_DISPLAYATTRIBUTE {
    let target = attr == TF_ATTR_TARGET_CONVERTED;
    let (style, line, bold) = match look {
        ReviewLook::BlueWave => (TF_LS_SQUIGGLE, rgb(0x25, 0x63, 0xEB), target),
        ReviewLook::TealWave => (TF_LS_SQUIGGLE, rgb(0x0E, 0x7F, 0x81), target),
        ReviewLook::AmberWave => (TF_LS_SQUIGGLE, rgb(0xB8, 0x6E, 0x00), target),
        ReviewLook::BlueDots => (TF_LS_DOT, rgb(0x25, 0x63, 0xEB), true),
        ReviewLook::PurpleDashes => (TF_LS_DASH, rgb(0x7C, 0x3A, 0xED), true),
        ReviewLook::YellowMarker => (TF_LS_DOT, rgb(0x8A, 0x6A, 0x00), target),
    };
    let marker = look == ReviewLook::YellowMarker;
    TF_DISPLAYATTRIBUTE {
        // 背景を塗るときは、暗い画面のアプリでも読めるように、文字の色も決める
        crText: if marker {
            rgb(0x1F, 0x1D, 0x1A)
        } else {
            TF_DA_COLOR::default()
        },
        crBk: if marker {
            rgb(0xFF, 0xF1, 0xB8)
        } else {
            TF_DA_COLOR::default()
        },
        lsStyle: style,
        fBoldLine: bold.into(),
        crLine: line,
        bAttr: attr,
    }
}

/// 提供する見た目の一覧(ID、説明、見た目)。
fn attributes() -> [(GUID, &'static str, TF_DISPLAYATTRIBUTE); 6] {
    let look = review_look();
    [
        (
            GUID_DISPLAY_ATTRIBUTE_INPUT,
            "KinaMoci 入力中",
            TF_DISPLAYATTRIBUTE {
                lsStyle: TF_LS_DOT,
                bAttr: TF_ATTR_INPUT,
                ..TF_DISPLAYATTRIBUTE::default()
            },
        ),
        (
            GUID_DISPLAY_ATTRIBUTE_CONVERTED,
            "KinaMoci 変換後",
            TF_DISPLAYATTRIBUTE {
                lsStyle: TF_LS_SOLID,
                bAttr: TF_ATTR_CONVERTED,
                ..TF_DISPLAYATTRIBUTE::default()
            },
        ),
        (
            GUID_DISPLAY_ATTRIBUTE_TARGET,
            "KinaMoci 選んでいる文節",
            TF_DISPLAYATTRIBUTE {
                lsStyle: TF_LS_SOLID,
                fBoldLine: true.into(),
                bAttr: TF_ATTR_TARGET_CONVERTED,
                ..TF_DISPLAYATTRIBUTE::default()
            },
        ),
        (
            GUID_DISPLAY_ATTRIBUTE_REVIEW_INPUT,
            "KinaMoci 間違っていそうな所(入力中)",
            review_attribute(look, TF_ATTR_INPUT),
        ),
        (
            GUID_DISPLAY_ATTRIBUTE_REVIEW_CONVERTED,
            "KinaMoci 間違っていそうな所(変換後)",
            review_attribute(look, TF_ATTR_CONVERTED),
        ),
        (
            GUID_DISPLAY_ATTRIBUTE_REVIEW_TARGET,
            "KinaMoci 間違っていそうな所(選んでいる文節)",
            review_attribute(look, TF_ATTR_TARGET_CONVERTED),
        ),
    ]
}

/// 見た目の1つ。
#[implement(ITfDisplayAttributeInfo)]
struct DisplayAttributeInfo {
    guid: GUID,
    description: &'static str,
    attribute: Cell<TF_DISPLAYATTRIBUTE>,
    _keep: KeepLoaded,
}

impl ITfDisplayAttributeInfo_Impl for DisplayAttributeInfo_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        guarded("GetGUID", || Ok(self.guid))
    }

    fn GetDescription(&self) -> Result<BSTR> {
        guarded("GetDescription", || Ok(BSTR::from(self.description)))
    }

    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        guarded("GetAttributeInfo", || {
            if pda.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: `pda` は null でない(上で確かめた)。呼び出し側が、有効な領域を渡す約束になっている
            unsafe { pda.write(self.attribute.get()) };
            Ok(())
        })
    }

    fn SetAttributeInfo(&self, pda: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        guarded("SetAttributeInfo", || {
            if pda.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: `pda` は null でない(上で確かめた)。呼び出し側が、有効な領域を渡す約束になっている
            self.attribute.set(unsafe { pda.read() });
            Ok(())
        })
    }

    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

fn info_at(index: usize) -> Option<ITfDisplayAttributeInfo> {
    attributes()
        .get(index)
        .map(|(guid, description, attribute)| {
            DisplayAttributeInfo {
                guid: *guid,
                description,
                attribute: Cell::new(*attribute),
                _keep: KeepLoaded::new(),
            }
            .into()
        })
}

/// ID から、見た目を探す。
pub fn find(guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
    if guid.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: `guid` は null でない(上で確かめた)。呼び出し側が、有効な領域を渡す約束になっている
    let wanted = unsafe { guid.read() };
    attributes()
        .iter()
        .position(|(g, _, _)| *g == wanted)
        .and_then(info_at)
        .ok_or_else(|| E_INVALIDARG.into())
}

/// 見た目の一覧を順に返す列挙子。
#[implement(IEnumTfDisplayAttributeInfo)]
struct EnumDisplayAttributeInfo {
    index: Cell<usize>,
    _keep: KeepLoaded,
}

fn enum_from(index: usize) -> IEnumTfDisplayAttributeInfo {
    EnumDisplayAttributeInfo {
        index: Cell::new(index),
        _keep: KeepLoaded::new(),
    }
    .into()
}

/// 新しい列挙子。
pub fn new_enum() -> IEnumTfDisplayAttributeInfo {
    enum_from(0)
}

impl IEnumTfDisplayAttributeInfo_Impl for EnumDisplayAttributeInfo_Impl {
    fn Clone(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        guarded("Clone", || Ok(enum_from(self.index.get())))
    }

    fn Next(
        &self,
        ulcount: u32,
        rginfo: *mut Option<ITfDisplayAttributeInfo>,
        pcfetched: *mut u32,
    ) -> Result<()> {
        guarded("Next", || {
            if rginfo.is_null() {
                return Err(E_POINTER.into());
            }
            let mut fetched = 0u32;
            while fetched < ulcount {
                let Some(info) = info_at(self.index.get()) else {
                    break;
                };
                // SAFETY: `rginfo` は、`ulcount` 個分の領域を指す(COM の約束)。`fetched < ulcount` なので範囲の中。
                // 中身は未初期化かもしれないので、古い値を drop しない `write` で書く
                unsafe { rginfo.add(fetched as usize).write(Some(info)) };
                self.index.set(self.index.get() + 1);
                fetched += 1;
            }
            if !pcfetched.is_null() {
                // SAFETY: `pcfetched` は null でない(上で確かめた)
                unsafe { pcfetched.write(fetched) };
            }
            // 要求した数に足りなかったときは、S_FALSE(失敗ではない)を返す約束
            if fetched == ulcount {
                Ok(())
            } else {
                Err(S_FALSE.into())
            }
        })
    }

    fn Reset(&self) -> Result<()> {
        self.index.set(0);
        Ok(())
    }

    fn Skip(&self, ulcount: u32) -> Result<()> {
        guarded("Skip", || {
            let left = attributes().len().saturating_sub(self.index.get());
            let skipped = left.min(ulcount as usize);
            self.index.set(self.index.get() + skipped);
            // 要求した数だけ飛ばせなかったときは、S_FALSE(失敗ではない)を返す約束
            if skipped == ulcount as usize {
                Ok(())
            } else {
                Err(S_FALSE.into())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    #[test]
    fn finds_attributes_by_guid() {
        let info = find(&GUID_DISPLAY_ATTRIBUTE_INPUT).unwrap();
        // SAFETY: 有効なインターフェースに対する呼び出し
        let guid = unsafe { info.GetGUID() }.unwrap();
        assert_eq!(guid, GUID_DISPLAY_ATTRIBUTE_INPUT);
        assert!(find(&GUID::from_u128(7)).is_err());
        assert!(find(std::ptr::null()).is_err());
    }

    #[test]
    fn enumerator_returns_all_attributes_then_stops() {
        let list = new_enum();
        let mut items: [Option<ITfDisplayAttributeInfo>; 7] = Default::default();
        let mut fetched = 0u32;
        // SAFETY: `items` は 7 個分の領域。`fetched` は有効な書き込み先
        // 7 個求めて 6 個しかないので、COM としては S_FALSE を返す(windows クレートの呼び出し側では、成功として見える)
        unsafe { list.Next(&mut items, &mut fetched) }.unwrap();
        assert_eq!(fetched, 6);
        assert!(items[..6].iter().all(Option::is_some) && items[6].is_none());
    }

    #[test]
    fn skipping_past_the_end_stops_at_the_end() {
        use windows::Win32::Foundation::S_OK;
        let list = new_enum();
        // S_FALSE と S_OK を見分けるために、COM の関数を直接呼ぶ
        let skip = |count| {
            // SAFETY: 有効なインターフェースの、自分の関数の表にある関数を呼ぶ
            unsafe { (list.vtable().Skip)(list.as_raw(), count) }
        };
        assert_eq!(skip(5), S_OK);
        assert_eq!(skip(1), S_OK);
        assert_eq!(skip(1), S_FALSE);
        for _ in 0..2 {
            assert_eq!(skip(u32::MAX), S_FALSE);
        }
    }

    #[test]
    fn review_marks_avoid_red_and_keep_the_state_underneath() {
        for look in ReviewLook::ALL {
            for attr in [TF_ATTR_INPUT, TF_ATTR_CONVERTED, TF_ATTR_TARGET_CONVERTED] {
                let a = review_attribute(look, attr);
                assert_eq!(a.bAttr, attr);
                assert_eq!(a.crLine.r#type, TF_CT_COLORREF);
                // SAFETY: COLORREF の型なので、`cr` が入っている
                let cr = unsafe { a.crLine.Anonymous.cr }.0;
                let (r, g, b) = (cr & 0xFF, (cr >> 8) & 0xFF, (cr >> 16) & 0xFF);
                // 赤が強く、緑と青が弱い色(赤い線)にしない
                assert!(!(r > 0xA0 && g < 0x60 && b < 0x60), "{look:?}");
                if attr == TF_ATTR_TARGET_CONVERTED {
                    assert!(a.fBoldLine.as_bool(), "{look:?}");
                }
            }
        }
        assert_eq!(ReviewLook::from_letter('b'), Some(ReviewLook::TealWave));
        assert_eq!(ReviewLook::from_letter('G'), None);
    }

    #[test]
    fn the_dll_stays_loaded_while_an_attribute_or_a_list_is_alive() {
        use crate::com::DllCanUnloadNow;
        use windows::Win32::Foundation::S_OK;
        assert_eq!(DllCanUnloadNow(), S_OK);
        let info = find(&GUID_DISPLAY_ATTRIBUTE_INPUT).unwrap();
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        drop(info);
        assert_eq!(DllCanUnloadNow(), S_OK);
        let list = new_enum();
        // SAFETY: 有効なインターフェースに対する呼び出し
        let copy = unsafe { list.Clone() }.unwrap();
        drop(list);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        drop(copy);
        assert_eq!(DllCanUnloadNow(), S_OK);
    }
}
