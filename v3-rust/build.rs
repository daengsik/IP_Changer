fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("화면 정의 컴파일 실패");

    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set_manifest_file("assets/app.manifest")
            .set("ProductName", "IP Changer")
            .set("FileDescription", "IP Changer")
            .compile_for("IPChanger")
            .expect("EXE 리소스 추가 실패");
    }
}
