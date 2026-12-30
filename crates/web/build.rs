use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../screen/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    let mut files = vec![];
    walk(&dist, &mut files);
    files.sort();
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let rel = f
            .strip_prefix(&dist)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let abs = f.canonicalize().unwrap();
        let _ = writeln!(
            code,
            "    (\"/{rel}\", include_bytes!({:?})),",
            abs.display().to_string()
        );
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("screen_files.rs");
    std::fs::write(out, code).unwrap();

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let crates = root.join("crates");
    println!("cargo:rerun-if-changed={}", crates.display());
    let mut sources = vec![];
    walk(&crates, &mut sources);
    sources.retain(|p| {
        let rel = p.strip_prefix(&crates).unwrap();
        rel.components()
            .nth(1)
            .is_some_and(|c| c.as_os_str() == "src")
            || rel.ends_with("build.rs")
            || rel.ends_with("Cargo.toml")
    });
    let lock = root.join("Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock.display());
    sources.push(lock);
    sources.sort();
    let mut name: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for b in bytes {
            name ^= u64::from(*b);
            name = name.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for f in files.iter().chain(&sources) {
        let rel = f.strip_prefix(&dist).or_else(|_| f.strip_prefix(&root));
        mix(rel.unwrap().to_string_lossy().as_bytes());
        mix(&std::fs::read(f).unwrap_or_default());
    }
    println!("cargo:rustc-env=STATION_BUILD={name:016x}");
}
