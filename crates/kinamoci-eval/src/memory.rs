//! プロセスのメモリの内訳(`--memory`)。Linux の `/proc/self/status` から読む。
//!
//! - **ヒープ等(RssAnon)**: 語彙の表など、プロセスが自分で確保したメモリ
//! - **ファイル(RssFile)**: mmap したファイルのうち、実際に読んで、プロセスの表に載ったページ
//!   (辞書・連接表・言語モデル。ファイルのキャッシュなので、メモリが足りなくなれば OS が手放せる)
//! - **合計(VmRSS)**: 上の 2 つに共有メモリ(RssShmem)を足したもの
//! - **最大(VmHWM)**: 合計の、これまでの最大

/// メモリの内訳(MiB)。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot {
    pub total: f64,
    pub anon: f64,
    pub file: f64,
    pub peak: f64,
}

/// `/proc/self/status` の文章から、内訳を取り出す。
pub fn parse(status: &str) -> Option<Snapshot> {
    let field = |name: &str| -> Option<f64> {
        let line = status.lines().find(|l| l.starts_with(name))?;
        Some(line.split_whitespace().nth(1)?.parse::<f64>().ok()? / 1024.0)
    };
    Some(Snapshot {
        total: field("VmRSS:")?,
        anon: field("RssAnon:")?,
        file: field("RssFile:")?,
        peak: field("VmHWM:")?,
    })
}

/// いまの内訳。分からない OS では `None`。
pub fn snapshot() -> Option<Snapshot> {
    parse(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// 1 行にして表示する。
pub fn print(label: &str) {
    match snapshot() {
        Some(s) => println!(
            "メモリ({label}): 合計 {:.0} MiB = ヒープ等 {:.0} + mmap したファイル {:.0}、最大 {:.0} MiB",
            s.total, s.anon, s.file, s.peak
        ),
        None => println!("メモリ({label}): この OS では取れません"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_parsed_into_mib() {
        let status = "Name:\tx\nVmHWM:\t  2048 kB\nVmRSS:\t 1024 kB\nRssAnon:\t 512 kB\nRssFile:\t 512 kB\nRssShmem:\t 0 kB\n";
        assert_eq!(
            parse(status),
            Some(Snapshot {
                total: 1.0,
                anon: 0.5,
                file: 0.5,
                peak: 2.0
            })
        );
        assert_eq!(parse("VmRSS: 1 kB\n"), None);
    }
}
