//! かな漢字変換のモデル(`.gguf`)を、ライセンスの情報つきのパックにする(`pack-model`)。
//!
//! 辞書のパックは、META をファイルの中に持つ。モデルは、**配布元のファイルを 1 バイトも変えずに**配りたいので、
//! META を隣のファイル(`zenz.gguf` なら `zenz.gguf.meta.json`)に書く。
//! META には、モデルの大きさと SHA-256 も入れる。重みの一部が壊れたモデルは、エラーにならずに動いてしまうため、
//! 読む側が、これと比べて見つける。

use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::sources::{SourcesFile, meta_json};

/// GGUF のファイルの先頭の 4 バイト。
const MAGIC: &[u8] = b"GGUF";

/// 作ったパックの情報。
#[derive(Debug)]
pub struct Report {
    pub meta_path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

/// モデルの隣に置く、META のファイルの場所。
pub fn meta_path(model: &Path) -> PathBuf {
    let mut name = model.as_os_str().to_owned();
    name.push(".meta.json");
    PathBuf::from(name)
}

/// モデルの大きさと SHA-256 を求める。GGUF でなければ、エラーにする。
fn digest(model: &Path) -> Result<(u64, String), Box<dyn Error>> {
    let error = |e: std::io::Error| format!("{} を読めません: {e}", model.display());
    let mut file = File::open(model).map_err(error)?;
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut head: Vec<u8> = Vec::new();
    // 1 MiB ずつ読む(small は 74 MB あるので、全部は載せない)
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buffer).map_err(error)?;
        if n == 0 {
            break;
        }
        if head.len() < MAGIC.len() {
            head.extend(buffer[..n].iter().take(MAGIC.len() - head.len()));
        }
        hasher.update(&buffer[..n]);
        size += n as u64;
    }
    if head != MAGIC {
        return Err(format!("{} は GGUF のファイルではありません", model.display()).into());
    }
    let sha256 = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((size, sha256))
}

/// `source_dir` のモデル(`file`)を `output` に写し、隣に META を書く。
pub fn pack(
    source_id: &str,
    sources: &SourcesFile,
    source_dir: &Path,
    file: &str,
    output: &Path,
) -> Result<Report, Box<dyn Error>> {
    let source = sources.get(source_id)?;
    let input = source_dir.join(file);
    // 同じファイルに書くと、読む前に空になる
    if output.exists() && std::fs::canonicalize(output)? == std::fs::canonicalize(&input)? {
        return Err("出力が、元のモデルと同じファイルです".into());
    }
    let meta = meta_json(
        &source.name,
        "conversion",
        "かな漢字変換のモデル",
        &[(source_id, source, source_dir)],
    )?;
    let mut meta: Value = serde_json::from_str(&meta)?;

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (size, sha256) = digest(&input)?;
    std::fs::copy(&input, output).map_err(|e| format!("{} に書けません: {e}", output.display()))?;
    meta["file"] = serde_json::json!({ "size": size, "sha256": sha256 });
    let meta_path = meta_path(output);
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)? + "\n")?;
    Ok(Report {
        meta_path,
        size,
        sha256,
    })
}

/// モデルの隣の META を読む。モデルが、META に書かれたものと違えば、エラーにする。
pub fn read_meta(model: &Path) -> Result<String, Box<dyn Error>> {
    let path = meta_path(model);
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "{} を読めません: {e}(モデルの META は pack-model が作ります)",
            path.display()
        )
    })?;
    let meta: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let (size, sha256) = digest(model)?;
    if meta["file"]["size"].as_u64() != Some(size)
        || meta["file"]["sha256"].as_str() != Some(sha256.as_str())
    {
        return Err(format!(
            "{} の中身が、META({})と違います",
            model.display(),
            path.display()
        )
        .into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::licenses;

    const SOURCES: &str = r#"
        [sources.m]
        name = "モデル"
        homepage = "https://example.com/m"
        revision = "abc"
        license = "CC-BY-SA-4.0"
        attribution = "作者"
        notices = ["NOTICE.txt"]
    "#;

    /// テストごとの作業フォルダ。終わったら消す。
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str, model: &[u8]) -> Dir {
            let dir = std::env::temp_dir()
                .join(format!("kinamoci-model-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("in.gguf"), model).unwrap();
            std::fs::write(dir.join("NOTICE.txt"), "表示の本文").unwrap();
            Dir(dir)
        }
        fn pack(&self, output: &str) -> Result<Report, Box<dyn Error>> {
            let sources: SourcesFile = toml::from_str(SOURCES).unwrap();
            pack("m", &sources, &self.0, "in.gguf", &self.0.join(output))
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn model_is_copied_unchanged_and_licenses_reads_its_meta() {
        let dir = Dir::new("ok", b"GGUF weights");
        let report = dir.pack("zenz.gguf").unwrap();
        let output = dir.0.join("zenz.gguf");
        assert_eq!(std::fs::read(&output).unwrap(), b"GGUF weights");
        assert_eq!(report.meta_path, dir.0.join("zenz.gguf.meta.json"));
        assert_eq!((report.size, report.sha256.len()), (12, 64));

        let info = licenses::read_pack(&output).unwrap();
        assert_eq!(info.license, "CC-BY-SA-4.0");
        assert_eq!(info.sources[0].attribution, "作者");
        assert_eq!(info.sources[0].notices[0].1, "表示の本文");
    }

    #[test]
    fn a_damaged_model_or_a_missing_meta_is_an_error() {
        let dir = Dir::new("damaged", b"GGUF weights");
        dir.pack("zenz.gguf").unwrap();
        let output = dir.0.join("zenz.gguf");
        // 大きさは同じで、重みの部分だけが違う
        std::fs::write(&output, b"GGUF weighty").unwrap();
        assert!(licenses::read_pack(&output).is_err());

        assert!(licenses::read_pack(&dir.0.join("in.gguf")).is_err());
    }

    #[test]
    fn other_files_and_writing_over_the_input_are_refused() {
        let dir = Dir::new("other", b"<html>not found</html>");
        assert!(dir.pack("zenz.gguf").is_err());
        assert!(!dir.0.join("zenz.gguf").exists());

        let dir = Dir::new("same", b"GGUF weights");
        assert!(dir.pack("in.gguf").is_err());
        assert_eq!(
            std::fs::read(dir.0.join("in.gguf")).unwrap(),
            b"GGUF weights"
        );
    }
}
