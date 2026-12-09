include!("../../build-support/version_info.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../assets/brand/kinamoci.ico");
    if targets_windows() {
        let rc = write_version_rc("kinamoci-settings-gpui", "KinaMoci の設定", false);
        // GPUI は、番号 1 のアイコンを、窓とタスクバーに使う
        let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/brand/kinamoci.ico")
            .display()
            .to_string()
            .replace('\\', "/");
        let mut text = std::fs::read_to_string(&rc).expect(".rc を読めませんでした");
        text.push_str(&format!("1 ICON \"{icon}\"\n"));
        std::fs::write(&rc, text).expect(".rc を書けませんでした");
        embed_resource::compile_for(rc, ["kinamoci-settings-gpui"], embed_resource::NONE)
            .manifest_required()
            .expect("版の情報を埋め込めませんでした");
    }
}
