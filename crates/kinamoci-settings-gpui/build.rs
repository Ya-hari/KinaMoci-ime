include!("../../build-support/version_info.rs");

/// 本体の版(ルートの `Cargo.toml` の `[workspace.package]` の `version`)。
/// この試作の版(0.0.0)は本体と切り離してあるので、画面に出す版は、ここから取る。
fn workspace_version() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    let text = std::fs::read_to_string(&path).expect("ルートの Cargo.toml を読めませんでした");
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
        } else if in_section && let Some(rest) = line.strip_prefix("version") {
            let value = rest.trim_start().strip_prefix('=').map(str::trim);
            if let Some(v) = value.and_then(|v| v.strip_prefix('"')?.split('"').next()) {
                return v.to_string();
            }
        }
    }
    panic!("[workspace.package] の version が見つかりません");
}

fn main() {
    println!("cargo:rustc-env=KINAMOCI_VERSION={}", workspace_version());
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
