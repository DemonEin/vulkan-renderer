use std::path::Path;
use std::process::Command;

const SHADER_DIR: &str = "shaders";

fn main() {
    println!("cargo:rerun-if-changed={}", SHADER_DIR);

    let out_dir: String = std::env::var("OUT_DIR").unwrap();
    let output_path: &Path = Path::new(&out_dir);
    for file in std::fs::read_dir(SHADER_DIR).unwrap() {
        let file = file.unwrap();
        let output_file_path = output_path.join(file.file_name());

        let compile_shader = || -> Result<(), ()> {
            if Command::new("glslc")
                .arg(file.path())
                .arg("-o".to_owned() + output_file_path.to_str().unwrap())
                .status()
                .unwrap()
                .success()
            {
                Ok(())
            } else {
                Err(())
            }
        };

        if let Ok(output_metadata) = std::fs::metadata(&output_file_path) {
            if file.metadata().unwrap().modified().unwrap() > output_metadata.modified().unwrap() {
                compile_shader().unwrap();
            }
        } else {
            compile_shader().unwrap();
        }
    }
}
