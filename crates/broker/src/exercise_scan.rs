use std::path::{Path, PathBuf};

const NAME: &str = "exercise_options";

pub(crate) fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(crate) fn code_only(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let mut out = String::with_capacity(src.len());
    let blank = |out: &mut String, from: usize, to: usize| {
        for &ch in &c[from..to.min(n)] {
            out.push(if ch == '\n' { '\n' } else { ' ' });
        }
    };
    let mut i = 0;
    while i < n {
        let ch = c[i];
        let prev_ident = i > 0 && is_ident(c[i - 1]);
        if ch == '/' && at(i + 1) == '/' {
            let mut j = i;
            while j < n && c[j] != '\n' {
                j += 1;
            }
            blank(&mut out, i, j);
            i = j;
        } else if ch == '/' && at(i + 1) == '*' {
            let (mut j, mut depth) = (i + 2, 1);
            while j < n && depth > 0 {
                if c[j] == '/' && at(j + 1) == '*' {
                    depth += 1;
                    j += 2;
                } else if c[j] == '*' && at(j + 1) == '/' {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            blank(&mut out, i, j);
            i = j;
        } else if !prev_ident
            && (ch == 'r' || ((ch == 'b' || ch == 'c') && at(i + 1) == 'r'))
            && raw_open(&c, if ch == 'r' { i + 1 } else { i + 2 }).is_some()
        {
            let start = if ch == 'r' { i + 1 } else { i + 2 };
            let hashes = raw_open(&c, start).unwrap_or(0);
            let mut j = start + hashes + 1;
            while j < n {
                if c[j] == '"' && (1..=hashes).all(|k| at(j + k) == '#') {
                    j += 1 + hashes;
                    break;
                }
                j += 1;
            }
            blank(&mut out, i, j);
            i = j;
        } else if ch == '"' {
            let mut j = i + 1;
            while j < n {
                if c[j] == '\\' {
                    j += 2;
                } else if c[j] == '"' {
                    j += 1;
                    break;
                } else {
                    j += 1;
                }
            }
            blank(&mut out, i, j);
            i = j;
        } else if ch == '\'' && at(i + 1) == '\\' {
            let mut j = i + 3;
            while j < n && c[j] != '\'' {
                j += 1;
            }
            blank(&mut out, i, j + 1);
            i = j + 1;
        } else if ch == '\'' && at(i + 2) == '\'' {
            blank(&mut out, i, i + 3);
            i += 3;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out
}

fn raw_open(c: &[char], from: usize) -> Option<usize> {
    let mut j = from;
    while c.get(j) == Some(&'#') {
        j += 1;
    }
    (c.get(j) == Some(&'"')).then_some(j - from)
}

fn uses(src: &str) -> Vec<usize> {
    let mut found = vec![];
    for (n, line) in code_only(src).lines().enumerate() {
        let mut from = 0;
        while let Some(k) = line[from..].find(NAME) {
            let s = from + k;
            let e = s + NAME.len();
            let before = line[..s].chars().next_back().is_some_and(is_ident);
            let after = line[e..].chars().next().is_some_and(is_ident);
            if !before && !after {
                found.push(n + 1);
                break;
            }
            from = e;
        }
    }
    found
}

fn rust_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let top_secret =
            dir == root && ["kalshi", "schwab", "gateway", "data", "logs"].contains(&name.as_str());
        if path.is_dir() {
            if name.starts_with('.') || name == "target" || name == "node_modules" || top_secret {
                continue;
            }
            rust_files(root, &path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn plant(src: &str) -> String {
    src.replace('@', NAME)
}

#[test]
fn every_spelling_of_the_exercise_call_is_caught() {
    let caught = [
        r##"let k = 1; Client::@(&c, &k);"##,
        r##"ibapi::Client::@(&c, &k).await;"##,
        r##"let f = Client::@;"##,
        r##"use ibapi::Client as C; let g = C::@;"##,
        r##"c.@(&k).await;"##,
        r##"let u = "https://x"; c.@(&k);"##,
        r##"let q = '"'; c.@(&k);"##,
        r##"let q = '\''; c.@(&k);"##,
        r##"let s = r#"a " // b"#; c.@(&k);"##,
        r##"/* a /* b */ c */ c.@(&k);"##,
        r##"fn f<'a>(x: &'a str) { c.@(x); }"##,
        r##"let s = "a\"b // c"; Client::@(&c, &k);"##,
    ];
    for src in caught.map(plant) {
        assert_eq!(uses(&src), vec![1], "not caught: {src}");
    }
    assert_eq!(uses(&plant("let s = \"x\";\nc\n    .@(&k);\n")), vec![3]);
    let missed = [
        r##"let s = "c.@(";"##,
        r##"/// calls `.@(` never"##,
        r##"// c.@(&k)"##,
        r##"let b = @_builder; let n = my_@;"##,
        r##"let s = r#"Client::@("#;"##,
        r##"let s = b"@";"##,
        r##"/* @ */"##,
        r##"let c = '\''; let s = "@";"##,
    ];
    for src in missed.map(plant) {
        assert!(uses(&src).is_empty(), "caught wrongly: {src}");
    }
}

#[test]
fn no_rust_file_names_the_exercise_call() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![];
    rust_files(&root, &root, &mut files);
    for must in [
        "crates/broker/src/lib.rs",
        "crates/broker/src/options.rs",
        "crates/engine/src/guard.rs",
        "crates/engine/tests/checks.rs",
        "tests/library_test/src/main.rs",
    ] {
        assert!(
            files.iter().any(|f| f.ends_with(must)),
            "{must} was not scanned"
        );
    }
    let mut hits = vec![];
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap_or_default();
        for line in uses(&src) {
            hits.push(format!("{}:{line}", f.display()));
        }
    }
    assert!(hits.is_empty(), "the exercise call is named: {hits:?}");
}
