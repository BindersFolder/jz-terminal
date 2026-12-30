use std::path::{Path, PathBuf};

pub const FORBIDDEN: &[&str] = &[
    "OrderDesk",
    "spawn_link",
    "start_link",
    "LinkPort",
    ".place_order(",
    ".cancel_order(",
    ".modify_order(",
    ".preview_order(",
    ".submit_order(",
    ".global_cancel(",
    "what_if",
    ".exercise_options(",
    ".place_option_order(",
    ".preview_option_order(",
    ".cancel_option_order(",
];

pub const ALLOWED: &[&str] = &["crates/engine/", "crates/broker/", "tests/library_test/"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub pattern: &'static str,
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if p.is_dir() {
            if name == "target" || name.starts_with('.') || name == "node_modules" {
                continue;
            }
            rust_files(&p, out);
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

pub fn scan(root: &Path) -> Vec<Violation> {
    let mut files = vec![];
    rust_files(root, &mut files);
    let mut found = vec![];
    for f in files {
        let rel = f
            .strip_prefix(root)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        if ALLOWED.iter().any(|a| rel.starts_with(a)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for p in FORBIDDEN {
                if code.contains(p) {
                    found.push(Violation {
                        file: PathBuf::from(&rel),
                        line: n + 1,
                        pattern: p,
                    });
                }
            }
        }
    }
    found
}

pub fn paper_feature_outside_engine(root: &Path) -> Vec<PathBuf> {
    fn manifests(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name == "target" || name.starts_with('.') || name == "node_modules" {
                    continue;
                }
                manifests(&p, out);
            } else if name == "Cargo.toml" {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    manifests(root, &mut files);
    files
        .into_iter()
        .filter(|f| {
            let rel = f
                .strip_prefix(root)
                .unwrap_or(f)
                .to_string_lossy()
                .replace('\\', "/");
            rel != "crates/engine/Cargo.toml"
                && std::fs::read_to_string(f).is_ok_and(|t| t.contains("paper-tests"))
        })
        .collect()
}

pub fn library_test_is_paper_only(root: &Path) -> Result<(), String> {
    let path = root.join("tests/library_test/src/main.rs");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let checks = [
        (
            "const ADDRESS: &str = \"127.0.0.1:4002\";",
            "fixed to port 4002",
        ),
        (
            "a.starts_with(\"DU\")",
            "refuses accounts that do not start with DU",
        ),
        ("REFUSING TO GO ON", "stops when an account is not paper"),
    ];
    for (needle, what) in checks {
        if !text.contains(needle) {
            return Err(format!("library_test is no longer {what}"));
        }
    }
    if text.contains("4001") || text.contains(".env") && text.contains("read_to_string") {
        return Err("library_test mentions the live port or reads .env".into());
    }
    Ok(())
}
