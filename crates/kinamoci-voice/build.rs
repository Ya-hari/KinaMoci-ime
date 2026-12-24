include!("../../build-support/version_info.rs");

fn main() {
    if targets_windows() {
        let rc = write_version_rc("kinamoci-voice", "KinaMoci 音声入力", false);
        embed_resource::compile_for(rc, ["kinamoci-voice"], embed_resource::NONE)
            .manifest_required()
            .expect("版の情報を埋め込めませんでした");
    }
}
