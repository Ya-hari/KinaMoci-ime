//! マイクの一覧と録音(WASAPI)、使えないときの理由。

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, IAudioCaptureClient,
    IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM,
    WAVEFORMATEX, eCapture, eConsole,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, PWSTR};

use crate::RATE;

/// Windows の設定の「マイク」のページ。
pub const SETTINGS_URI: &str = "ms-settings:privacy-microphone";

/// Windows の設定のどこで、マイクが止められているか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// この PC 全体
    Device,
    /// このユーザーのアプリ全部
    Apps,
    /// ストアアプリではない、ふつうのアプリ(KinaMoci も)
    DesktopApps,
    /// 会社や学校などの管理
    Policy,
    /// 断られたが、どこかは分からない
    Unknown,
}

#[derive(Debug)]
pub enum MicError {
    Blocked(Block),
    /// マイクが 1 つもない
    None,
    /// 選んだマイクが、つながっていない
    NotFound,
    /// 録音の途中で外れた
    Lost,
    InUse,
    Other(windows::core::Error),
}

impl MicError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Blocked(Block::Policy) => "mic_policy",
            Self::Blocked(_) => "mic_blocked",
            Self::None => "mic_none",
            Self::NotFound => "mic_not_found",
            Self::Lost => "mic_lost",
            Self::InUse => "mic_in_use",
            Self::Other(_) => "mic_failed",
        }
    }

    /// 開けば直せる、Windows の設定のページ。
    pub fn settings(&self) -> Option<&'static str> {
        match self {
            Self::Blocked(Block::Policy) => None,
            Self::Blocked(_) => Some(SETTINGS_URI),
            _ => None,
        }
    }
}

impl fmt::Display for MicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const PAGE: &str = "Windows の「設定」→「プライバシーとセキュリティ」→「マイク」";
        let switch = |name: &str| {
            format!(
                "Windows の設定で、マイクが許可されていません。{PAGE}で、「{name}」をオンにしてください"
            )
        };
        let text = match self {
            Self::Blocked(Block::Device) => switch("マイクへのアクセス"),
            Self::Blocked(Block::Apps) => switch("アプリにマイクへのアクセスを許可する"),
            Self::Blocked(Block::DesktopApps) => switch("デスクトップ アプリにマイクへのアクセスを許可する"),
            Self::Blocked(Block::Policy) => {
                "この PC を管理している会社や学校などの決まりで、マイクが止められています。管理者に確かめてください".into()
            }
            Self::Blocked(Block::Unknown) => {
                format!("マイクを使うことを、Windows に断られました。{PAGE}の、3 つのスイッチがどれもオンか確かめてください")
            }
            Self::None => "マイクが見つかりません。つないでから、もう一度試してください".into(),
            Self::NotFound => {
                "選んだマイクがつながっていません。つなぐか、KinaMoci の設定で別のマイクを選んでください".into()
            }
            Self::Lost => "マイクが外れました".into(),
            Self::InUse => "ほかのアプリがマイクを独り占めしています。そのアプリを閉じてから、もう一度試してください".into(),
            Self::Other(e) => format!("マイクを使えません({:#010x})", e.code().0),
        };
        f.write_str(&text)
    }
}

impl From<windows::core::Error> for MicError {
    fn from(e: windows::core::Error) -> Self {
        match e.code() {
            E_ACCESSDENIED => Self::Blocked(blocked().unwrap_or_else(|| {
                if policy_denies() {
                    Block::Policy
                } else {
                    Block::Unknown
                }
            })),
            AUDCLNT_E_DEVICE_INVALIDATED => Self::Lost,
            AUDCLNT_E_DEVICE_IN_USE => Self::InUse,
            _ => Self::Other(e),
        }
    }
}

const CONSENT: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

fn registry_text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 64];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: 名前は呼び出しの間生きている NUL 終わりの文字列。size は buffer のバイト数
    let status = unsafe {
        let (key, name) = (HSTRING::from(key), HSTRING::from(name));
        RegGetValueW(
            root,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let length = buffer.iter().position(|c| *c == 0)?;
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buffer[..length]))
}

/// マイクを止めているスイッチ。上から順に見て、最初に見つかったもの。
fn blocked_by(value: impl Fn(HKEY, &str) -> Option<String>) -> Option<Block> {
    let desktop = format!(r"{CONSENT}\NonPackaged");
    [
        (HKEY_LOCAL_MACHINE, CONSENT, Block::Device),
        (HKEY_CURRENT_USER, CONSENT, Block::Apps),
        (HKEY_CURRENT_USER, desktop.as_str(), Block::DesktopApps),
    ]
    .into_iter()
    .find(|(root, key, _)| value(*root, key).is_some_and(|v| v == "Deny"))
    .map(|(_, _, block)| block)
}

fn blocked() -> Option<Block> {
    blocked_by(|root, key| registry_text(root, key, "Value"))
}

fn policy_denies() -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: 名前は 'static の文字列。value は 4 バイトで、size もそう
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::w!(r"SOFTWARE\Policies\Microsoft\Windows\AppPrivacy"),
            windows::core::w!("LetAppsAccessMicrophone"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value == 2
}

/// COM を使う間、持っておく。
struct Com;

impl Com {
    fn new() -> Result<Self, MicError> {
        // SAFETY: このスレッドで初めて呼ぶ。Drop で、同じスレッドで終える(Com はスレッドの外に出さない)
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: new の CoInitializeEx が成功したときだけ、ここに来る
        unsafe { CoUninitialize() };
    }
}

/// Windows が確保した文字列を写して、返す。
fn take(text: PWSTR) -> String {
    // SAFETY: 呼ぶ側が、Windows から受け取ったばかりの、NUL 終わりの文字列を渡す。ここで 1 回だけ返す
    unsafe {
        let copy = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        copy
    }
}

pub struct Mic {
    pub id: String,
    pub name: String,
    pub default: bool,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    // SAFETY: COM を始めたスレッドで呼ぶ
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn id_of(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: device は生きている。返った文字列は take が返す
    unsafe { device.GetId().map(take) }
}

fn name_of(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: device は生きている。受け取った値は、使ったあとで片付ける
    unsafe {
        let mut value = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?;
        let name = PropVariantToStringAlloc(&value).map(take);
        let _ = PropVariantClear(&mut value);
        name
    }
}

/// つながっているマイク。別のスレッドで調べるので、呼ぶ側の COM の状態によらない。
pub fn list() -> Result<Vec<Mic>, MicError> {
    std::thread::spawn(|| {
        let _com = Com::new()?;
        let all = enumerator()?;
        // SAFETY: all は生きている
        let default = unsafe { all.GetDefaultAudioEndpoint(eCapture, eConsole) };
        let default = default.and_then(|d| id_of(&d)).unwrap_or_default();
        // SAFETY: 番号は GetCount の範囲
        unsafe {
            let found = all.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut mics = Vec::new();
            for i in 0..found.GetCount()? {
                let device = found.Item(i)?;
                let id = id_of(&device)?;
                let name = name_of(&device).unwrap_or_else(|_| "(名前のないマイク)".into());
                mics.push(Mic {
                    default: id == default,
                    id,
                    name,
                });
            }
            Ok(mics)
        }
    })
    .join()
    .unwrap_or(Err(MicError::None))
}

/// 録音中のマイク。捨てると止まる。
pub struct Recording {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 録音を始める。`id` がなければ、Windows の既定のマイク。音か、止まった理由(1 回だけ)を `tell` に渡す。
pub fn record(
    id: Option<String>,
    tell: impl Fn(Result<Vec<f32>, MicError>) + Send + 'static,
) -> Recording {
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        if let Err(e) = capture(id.as_deref(), &stopping, &tell) {
            tell(Err(e));
        }
    });
    Recording {
        stop,
        thread: Some(thread),
    }
}

fn capture(
    id: Option<&str>,
    stop: &AtomicBool,
    tell: &dyn Fn(Result<Vec<f32>, MicError>),
) -> Result<(), MicError> {
    // 止められていても、エラーにならず無音が届くことがあるかもしれないので、先に見る
    if let Some(block) = blocked() {
        return Err(MicError::Blocked(block));
    }
    let _com = Com::new()?;
    let all = enumerator()?;
    let missing = HRESULT::from_win32(ERROR_NOT_FOUND.0);
    let device = match id {
        // SAFETY: id は、呼び出しの間生きている
        Some(id) => unsafe { all.GetDevice(PCWSTR(HSTRING::from(id).as_ptr())) }.map_err(|e| {
            if e.code() == E_ACCESSDENIED {
                e.into()
            } else {
                MicError::NotFound
            }
        })?,
        // SAFETY: all は生きている
        None => unsafe { all.GetDefaultAudioEndpoint(eCapture, eConsole) }.map_err(|e| {
            if e.code() == missing {
                MicError::None
            } else {
                e.into()
            }
        })?,
    };
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: format は呼び出しの間生きている。16 kHz・1 チャンネルへの変換は、Windows に任せる
    let (client, reader): (IAudioClient, IAudioCaptureClient) = unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| {
            if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                MicError::NotFound
            } else {
                e.into()
            }
        })?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            5_000_000, // 0.5 秒分(100 ナノ秒の単位)。PC が混んでいても、音を落とさないように
            0,
            &format,
            None,
        )?;
        let reader = client.GetService()?;
        client.Start()?;
        (client, reader)
    };
    let result = read(&reader, stop, tell);
    // SAFETY: client は生きている
    let _ = unsafe { client.Stop() };
    result
}

fn read(
    reader: &IAudioCaptureClient,
    stop: &AtomicBool,
    tell: &dyn Fn(Result<Vec<f32>, MicError>),
) -> Result<(), MicError> {
    loop {
        // 止める合図のあとも、届いている分は最後まで読む
        let last = stop.load(Ordering::Relaxed);
        let mut samples = Vec::new();
        // SAFETY: GetBuffer が返した範囲だけを読み、同じ数で ReleaseBuffer を呼ぶ。形は 16 ビット・1 チャンネル
        unsafe {
            while reader.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    samples.resize(samples.len() + frames as usize, 0.0);
                } else {
                    let sound = std::slice::from_raw_parts(data.cast::<i16>(), frames as usize);
                    samples.extend(sound.iter().map(|s| f32::from(*s) / 32_768.0));
                }
                reader.ReleaseBuffer(frames)?;
            }
        }
        if !samples.is_empty() {
            tell(Ok(samples));
        }
        if last {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_switch_that_is_off() {
        let with = |off: &'static [(HKEY, bool)]| {
            blocked_by(move |root, key| {
                let desktop = key.ends_with("NonPackaged");
                Some(
                    if off.contains(&(root, desktop)) {
                        "Deny"
                    } else {
                        "Allow"
                    }
                    .to_string(),
                )
            })
        };
        assert_eq!(with(&[]), None);
        assert_eq!(
            with(&[(HKEY_LOCAL_MACHINE, false), (HKEY_CURRENT_USER, true)]),
            Some(Block::Device)
        );
        assert_eq!(with(&[(HKEY_CURRENT_USER, false)]), Some(Block::Apps));
        assert_eq!(with(&[(HKEY_CURRENT_USER, true)]), Some(Block::DesktopApps));
        assert_eq!(
            blocked_by(|_, _| None),
            None,
            "値がなければ、止められていない"
        );

        let e = MicError::Blocked(Block::DesktopApps);
        assert!(
            e.to_string()
                .contains("「デスクトップ アプリにマイクへのアクセスを許可する」をオン")
        );
        assert_eq!(
            (e.code(), e.settings()),
            ("mic_blocked", Some(SETTINGS_URI))
        );
        assert_eq!(MicError::Blocked(Block::Policy).settings(), None);
    }
}
