include!("../../build-support/version_info.rs");

fn main() {
    if targets_windows() {
        let rc = write_version_rc("kinamoci_tsf", "KinaMoci 入力メソッド", true);
        add_icon(&rc);
        // cdylib にも付くように、このパッケージの全部の成果物に入れる
        embed_resource::compile_for_everything(rc, embed_resource::NONE)
            .manifest_required()
            .expect("版の情報を埋め込めませんでした");
    }
}

/// Win+Space の一覧とタスクバーに出すアイコンを、DLL に入れる(登録のときに、この DLL の最初のアイコンを指す)。
fn add_icon(rc: &std::path::Path) {
    println!("cargo:rerun-if-changed=../../assets/brand/kinamoci.ico");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR がありません");
    // .rc の文字列では、`\` が特別な意味を持つので、`/` にする
    let icon = format!("{manifest}/../../assets/brand/kinamoci.ico").replace('\\', "/");
    let mut text = std::fs::read_to_string(rc).expect(".rc を読めませんでした");
    text.push_str(&format!("100 ICON \"{icon}\"\n"));
    std::fs::write(rc, text).expect(".rc を書けませんでした");
}
