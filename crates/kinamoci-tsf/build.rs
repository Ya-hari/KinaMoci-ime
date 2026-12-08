include!("../../build-support/version_info.rs");

fn main() {
    if targets_windows() {
        let rc = write_version_rc("kinamoci_tsf", "KinaMoci 入力メソッド", true);
        // cdylib にも付くように、このパッケージの全部の成果物に入れる
        embed_resource::compile_for_everything(rc, embed_resource::NONE)
            .manifest_required()
            .expect("版の情報を埋め込めませんでした");
    }
}
