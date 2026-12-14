//! テストで使う共通の部品。

use kinamoci_dict::{Connection, ConnectionBuilder, Dictionary, DictionaryBuilder, Entry};

use crate::Converter;

/// data/testdict のミニ辞書とテスト用の連接表から変換器を作る。
pub fn mini() -> Converter {
    mini_with(&[])
}

/// [`mini`] の辞書に、語(読み, 左 ID, 右 ID, コスト, 表記)を足した変換器。
pub fn mini_with(extra: &[(&str, u16, u16, i16, &str)]) -> Converter {
    build(extra, None)
}

/// [`mini`] に、英単語の辞書(読み, 表記)を足した変換器。`name` は辞書の名前(英単語の辞書は `english`)。
pub fn mini_with_english(name: &str, words: &[(&str, &str)]) -> Converter {
    build(&[], Some((name, words)))
}

fn build(
    extra: &[(&str, u16, u16, i16, &str)],
    english: Option<(&str, &[(&str, &str)])>,
) -> Converter {
    let conn_text = include_str!("../../../data/testdict/mini-connection.tsv");
    let conn_bytes = ConnectionBuilder::from_text(conn_text)
        .unwrap()
        .build()
        .unwrap();
    let connection = Connection::from_bytes(conn_bytes).unwrap();

    let mut builder = DictionaryBuilder::new(connection.pos_system_id());
    for line in include_str!("../../../data/testdict/mini.tsv").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let entry = Entry::new(
            f[4],
            f[1].parse().unwrap(),
            f[2].parse().unwrap(),
            f[3].parse().unwrap(),
        );
        builder.add(f[0], entry).unwrap();
    }
    for &(reading, left, right, cost, surface) in extra {
        let entry = Entry::new(surface, left, right, cost);
        builder.add(reading, entry).unwrap();
    }
    let dict = Dictionary::from_bytes(builder.build().unwrap()).unwrap();
    let mut dictionaries = vec![dict];
    if let Some((name, words)) = english {
        let mut b = DictionaryBuilder::new(connection.pos_system_id());
        b.set_meta_json(format!(r#"{{"name":"{name}"}}"#));
        for &(reading, surface) in words {
            b.add(reading, Entry::new(surface, 1, 1, 3000)).unwrap();
        }
        dictionaries.push(Dictionary::from_bytes(b.build().unwrap()).unwrap());
    }
    Converter::new(dictionaries, connection).unwrap()
}
