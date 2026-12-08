include!("../../build-support/version_info.rs");

fn main() {
    if !targets_windows() {
        return;
    }
    // 2 つの実行ファイルは、説明が違うので、別々に埋め込む
    for (name, description) in [
        ("kinamoci-server", "KinaMoci 変換サーバー"),
        ("kinamoci-ctl", "KinaMoci サーバーの操作コマンド"),
    ] {
        let rc = write_version_rc(name, description, false);
        embed_resource::compile_for(rc, [name], embed_resource::NONE)
            .manifest_required()
            .expect("版の情報を埋め込めませんでした");
    }
}
