use std::io::{Read, Write};
use std::path::Path;

pub fn run(
    root: &Path,
    args: &[String],
    input: impl Read,
    terminal: bool,
    out: &mut impl Write,
    err: &mut impl Write,
) -> bool {
    let r = if args.is_empty() {
        schwab::keep::keys_from(root, input, terminal)
    } else {
        Err("takes no arguments: pipe in two lines, the Client ID then the Client Secret; nothing was saved".into())
    };
    match r {
        Ok(()) => {
            note_change(root);
            let _ = writeln!(out, "saved");
            true
        }
        Err(e) => {
            let _ = writeln!(err, "{e}");
            false
        }
    }
}

fn note_change(root: &Path) {
    let db = root.join("data/station.db");
    if db.exists()
        && let Ok(s) = store::Store::open(&db)
    {
        let _ = s.insert_change(
            "schwab_key",
            "",
            "Schwab Client ID and Client Secret saved (station schwab-keys; kept in schwab/ only); sign in again",
            "station schwab-keys",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "ID-FROM-THE-MAC-0001";
    const SECRET: &str = "SECRET-FROM-THE-MAC-0001";

    fn files_but_the_key(dir: &Path) -> String {
        let mut out = String::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.push_str(&files_but_the_key(&p));
            } else if !p.ends_with("schwab/app.key") && !p.ends_with("schwab/mcp/credentials.yaml")
            {
                out.push_str(&std::fs::read_to_string(&p).unwrap_or_default());
            }
        }
        out
    }

    fn go(dir: &Path, args: &[&str], input: &str, terminal: bool) -> (bool, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ok = run(dir, &args, input.as_bytes(), terminal, &mut out, &mut err);
        let text = format!(
            "{}{}",
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap()
        );
        for v in [ID, SECRET, &ID.len().to_string(), &SECRET.len().to_string()] {
            assert!(!text.contains(v), "{v} in {text}");
        }
        (ok, text)
    }

    #[test]
    fn two_lines_are_saved_where_setup_saves_them() {
        let d = tempfile::tempdir().unwrap();
        let (ok, text) = go(d.path(), &[], &format!(" {ID}\r\n{SECRET} \n"), false);
        assert!(ok);
        assert_eq!(text, "saved\n");
        let e = tempfile::tempdir().unwrap();
        schwab::keep::set_app(e.path(), ID, SECRET).unwrap();
        assert_eq!(
            std::fs::read(d.path().join("schwab/app.key")).unwrap(),
            std::fs::read(e.path().join("schwab/app.key")).unwrap()
        );
        let rest = files_but_the_key(d.path());
        assert!(!rest.contains(ID) && !rest.contains(SECRET));
        assert_eq!(
            std::fs::read(d.path().join("schwab/mcp/credentials.yaml")).unwrap(),
            std::fs::read(e.path().join("schwab/mcp/credentials.yaml")).unwrap()
        );
    }

    #[test]
    fn a_terminal_an_argument_or_other_than_two_lines_saves_nothing() {
        for (args, input, terminal) in [
            (vec![], format!("{ID}\n{SECRET}\n"), true),
            (vec![ID], format!("{ID}\n{SECRET}\n"), false),
            (vec![], format!("{ID}\n"), false),
            (vec![], format!("{ID}\n{SECRET}\nmore\n"), false),
        ] {
            let d = tempfile::tempdir().unwrap();
            let (ok, text) = go(d.path(), &args, &input, terminal);
            assert!(!ok, "{text}");
            assert!(text.contains("nothing was saved"), "{text}");
            assert!(!d.path().join("schwab/app.key").exists());
        }
    }
}
