// Windows の実行ファイルと DLL に、版の情報(プロパティの「詳細」に出るもの)を入れる。
// kinamoci-tsf・kinamoci-server・kinamoci-settings・kinamoci-voice・kinamoci-zenz の build.rs が、include! して使う。
// 版は、Cargo.toml の版(CARGO_PKG_VERSION)。製品名と著作権は、setup.exe(packaging/kinamoci.iss)と同じにする。
// そろっているかは、packaging/check-version-info.ps1 が確かめる。

/// 版の情報を書いた .rc を OUT_DIR に作って、その場所を返す。`dll` は、DLL なら true。
fn write_version_rc(name: &str, description: &str, dll: bool) -> std::path::PathBuf {
    println!("cargo:rerun-if-changed=../../build-support/version_info.rs");
    let var = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("{key} がありません"));
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        var("CARGO_PKG_VERSION_MAJOR"),
        var("CARGO_PKG_VERSION_MINOR"),
        var("CARGO_PKG_VERSION_PATCH")
    );
    let file_type = if dll { "0x2L" } else { "0x1L" };
    // 0x0411 は日本語、1200(0x04b0)は Unicode
    let rc = format!(
        r#"#pragma code_page(65001)
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE {file_type}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "041104b0"
    BEGIN
      VALUE "ProductName", "KinaMoci"
      VALUE "ProductVersion", "{version}"
      VALUE "FileVersion", "{version}"
      VALUE "FileDescription", "{description}"
      VALUE "LegalCopyright", "Copyright (c) ya-hari"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x411, 1200
  END
END
"#
    );
    let path = std::path::Path::new(&var("OUT_DIR")).join(format!("{name}.rc"));
    std::fs::write(&path, rc).expect(".rc を書けませんでした");
    path
}

/// Windows 向けのビルドかどうか(Linux の CI では、何も埋め込まない)。
fn targets_windows() -> bool {
    std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows")
}
