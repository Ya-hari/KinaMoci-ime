include!("../../build-support/version_info.rs");

fn main() {
    slint_build::compile("ui/app.slint").unwrap();
    if targets_windows() {
        let rc = write_version_rc("kinamoci-settings", "KinaMoci の設定", false);
        embed_resource::compile_for(rc, ["kinamoci-settings"], embed_resource::NONE)
            .manifest_required()
            .expect("版の情報を埋め込めませんでした");
    }
}
