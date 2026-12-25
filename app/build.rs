use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let library = HashMap::from([("lucide".to_string(), PathBuf::from(lucide_slint::lib()))]);
    let config = slint_build::CompilerConfiguration::new().with_library_paths(library);
    slint_build::compile_with_config("ui/launcher.slint", config)
        .expect("Slint compilation failed");

    println!("cargo:rerun-if-changed=assets/lumos.ico");
    println!("cargo:rerun-if-changed=assets/lumos.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon_with_id("assets/lumos.ico", "1")
            .set("ProductName", "Lumos")
            .set("FileDescription", "Lumos")
            .set_manifest_file("assets/lumos.manifest")
            .compile()
            .expect("embedding the icon failed");
    }
}
