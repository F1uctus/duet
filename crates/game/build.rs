use std::{env, fs, path::Path};

fn collect(root: &Path, dir: &Path, output: &mut String) -> std::io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect(root, &path, output)?;
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let full = path.canonicalize()?;
            output.push_str(&format!(
                "duet_rooms::Asset {{ name: {name:?}, content: include_bytes!({full:?}) }},\n"
            ));
        }
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-env-changed=DUET_BUNDLE_WEB");
    let file = Path::new(&env::var_os("OUT_DIR").unwrap()).join("web_assets.rs");
    let mut contents = String::from("static WEB_FILES: &[duet_rooms::Asset] = &[\n");
    if let Some(path) = env::var_os("DUET_BUNDLE_WEB") {
        let root = Path::new(&path);
        println!("cargo:rerun-if-changed={}", root.display());
        collect(root, root, &mut contents)?;
    }
    contents.push_str("];\n");
    fs::write(file, contents)
}
