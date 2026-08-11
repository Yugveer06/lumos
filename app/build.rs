use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let library = HashMap::from([("lucide".to_string(), PathBuf::from(lucide_slint::lib()))]);
    let config = slint_build::CompilerConfiguration::new().with_library_paths(library);
    slint_build::compile_with_config("ui/launcher.slint", config)
        .expect("Slint compilation failed");
}
