//! このプロセスのメモリ(MiB)。

/// (今の常駐, 常駐の最大, このプロセスだけの分)。
/// 常駐には、mmap したファイルのページも入る。「このプロセスだけの分」は、Windows では確保した量、Linux では RssAnon。
#[cfg(windows)]
pub fn now() -> [f64; 3] {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: 構造体の大きさを渡して、このプロセスの数を受け取るだけ
    let c = unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        c
    };
    [c.WorkingSetSize, c.PeakWorkingSetSize, c.PagefileUsage].map(|v| v as f64 / 1048576.0)
}

#[cfg(not(windows))]
pub fn now() -> [f64; 3] {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    ["VmRSS:", "VmHWM:", "RssAnon:"].map(|key| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
            .unwrap_or(0.0)
            / 1024.0
    })
}

/// このプロセスの優先度を、普通より下げる(Windows だけ)。
pub fn lower_priority() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
        };
        // SAFETY: このプロセスの疑似ハンドルと、定数を渡すだけ
        unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
    }
}
