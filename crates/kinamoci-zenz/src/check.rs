//! モデルのファイルを、隣の META(`<ファイル名>.meta.json`。`kinamoci-dictool pack-model` が作る)と照らす。
//! 大きさかハッシュが違うもの、META のないものは、動かさない(壊れたファイルを llama.cpp に読ませない)。

use std::error::Error;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub fn verify(model: &Path) -> Result<(), Box<dyn Error>> {
    let mut meta = model.as_os_str().to_owned();
    meta.push(".meta.json");
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(PathBuf::from(meta))?)?;
    let file = &meta["file"];
    let (Some(size), Some(sha256)) = (file["size"].as_u64(), file["sha256"].as_str()) else {
        return Err("META に、ファイルの大きさとハッシュがありません".into());
    };
    let mut input = File::open(model)?;
    if input.metadata()?.len() != size {
        return Err("モデルの大きさが、META と違います".into());
    }
    if !hash(&mut input)?.eq_ignore_ascii_case(sha256) {
        return Err("モデルのハッシュが、META と違います".into());
    }
    Ok(())
}

fn hash(input: &mut impl Read) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        match input.read(&mut buffer)? {
            0 => break,
            n => hasher.update(&buffer[..n]),
        }
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_that_matches_its_meta_passes() {
        let dir = std::env::temp_dir().join(format!("kinamoci-zenz-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (model, meta) = (dir.join("m.gguf"), dir.join("m.gguf.meta.json"));
        std::fs::write(&model, b"abc").unwrap();
        assert!(verify(&model).is_err(), "META がない");
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let write = |size: u64, sha: &str| {
            let text = format!(r#"{{"file":{{"size":{size},"sha256":"{sha}"}}}}"#);
            std::fs::write(&meta, text).unwrap();
        };
        write(3, sha);
        verify(&model).unwrap();
        write(4, sha);
        assert!(verify(&model).is_err());
        write(3, &sha.replace('b', "c"));
        assert!(verify(&model).is_err());
        std::fs::write(&meta, "{}").unwrap();
        assert!(verify(&model).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
