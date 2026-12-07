//! テストで使う共通の部品。

use kinamoci_dict::{Connection, ConnectionBuilder, Dictionary, DictionaryBuilder, Entry};

use crate::Converter;

/// data/testdict のミニ辞書とテスト用の連接表から変換器を作る。
pub fn mini() -> Converter {
    mini_with(&[])
}

/// [`mini`] の辞書に、語(読み, 左 ID, 右 ID, コスト, 表記)を足した変換器。
pub fn mini_with(extra: &[(&str, u16, u16, i16, &str)]) -> Converter {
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
    Converter::new(vec![dict], connection).unwrap()
}
