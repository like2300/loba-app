use std::env::var;

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("interface Slint invalide");
    if var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        println!("cargo:rerun-if-changed=paquet/windows");
        winresource::WindowsResource::new()
            .set_icon("paquet/windows/loba.ico")
            .set_manifest_file("paquet/windows/loba.manifest")
            .set_language(0x040c)
            .set("ProductName", "Loba")
            .set("FileDescription", "Loba")
            .compile()
            .expect("ressources Windows invalides");
    }
}
