use std::collections::BTreeSet;

pub fn tokens(text: &str) -> Vec<String> {
    let b: Vec<char> = text.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_alphanumeric() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push(b[s..i].iter().collect());
        } else if c == ':' && b.get(i + 1) == Some(&':') {
            out.push("::".into());
            i += 2;
        } else {
            if !c.is_whitespace() {
                out.push(c.to_string());
            }
            i += 1;
        }
    }
    out
}

pub fn has_ident(text: &str, name: &str) -> bool {
    tokens(text).iter().any(|t| t == name)
}

pub fn has_call(text: &str, name: &str) -> bool {
    let t = tokens(text);
    t.iter().enumerate().any(|(i, w)| {
        w == name
            && i > 0
            && (t[i - 1] == "." || t[i - 1] == "::")
            && t.get(i + 1).is_some_and(|n| n == "(" || n == "::")
    })
}

pub fn has_method_call(text: &str, name: &str) -> bool {
    let t = tokens(text);
    t.iter().enumerate().any(|(i, w)| {
        w == name && i > 0 && t[i - 1] == "." && t.get(i + 1).is_some_and(|n| n == "(" || n == "::")
    })
}

pub fn has_member(text: &str, name: &str) -> bool {
    let t = tokens(text);
    t.iter()
        .enumerate()
        .any(|(i, w)| w == name && i > 0 && t[i - 1] == ".")
}

pub fn ident_containing(text: &str, part: &str) -> Option<String> {
    tokens(text).into_iter().find(|t| t.contains(part))
}

pub fn names_crate_path(text: &str, krate: &str) -> bool {
    let t = tokens(text);
    t.iter().enumerate().any(|(i, w)| {
        w.ends_with(krate)
            && t.get(i + 1).is_some_and(|n| n == "::")
            && !(i >= 2 && t[i - 1] == "::" && t[i - 2] == "news")
    })
}

pub fn without(text: &str, drop: &[&str]) -> String {
    tokens(text)
        .into_iter()
        .filter(|t| !drop.contains(&t.as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn is_module_file(rel: &str) -> bool {
    let crates = [
        "crates/alpaca/src/",
        "crates/webull/src/",
        "crates/moomoo_trade/src/",
    ];
    rel.ends_with(".rs")
        && (matches!(
            rel,
            "crates/store/src/alpaca.rs"
                | "crates/store/src/alpaca_exits.rs"
                | "crates/store/src/exits.rs"
                | "crates/store/src/webull_exits.rs"
                | "crates/store/src/webull.rs"
                | "crates/store/src/ticket_orders.rs"
                | "crates/store/src/moomoo.rs"
                | "crates/web/src/alpaca_ticket.rs"
                | "crates/web/src/alpaca_exits.rs"
                | "crates/web/src/exits.rs"
                | "crates/web/src/webull_exits.rs"
                | "crates/web/src/webull_ticket.rs"
        ) || (crates.iter().any(|c| rel.starts_with(c)) && !rel.ends_with("/fake.rs")))
}

fn fn_names(text: &str, only_pub: bool) -> BTreeSet<String> {
    let t = tokens(text);
    let mut out = BTreeSet::new();
    for (i, w) in t.iter().enumerate() {
        if w != "fn" {
            continue;
        }
        let Some(name) = t.get(i + 1) else { continue };
        if !name
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
        {
            continue;
        }
        if only_pub {
            let mut j = i;
            if j > 0 && t[j - 1] == "async" {
                j -= 1;
            }
            if j > 0 && t[j - 1] == ")" {
                while j > 0 && t[j - 1] != "(" {
                    j -= 1;
                }
                j = j.saturating_sub(1);
            }
            if !(j > 0 && t[j - 1] == "pub") {
                continue;
            }
        }
        out.insert(name.clone());
    }
    out
}

#[derive(Debug)]
pub struct Derived {
    pub anywhere: Vec<String>,
    pub calls: Vec<String>,
    pub methods: Vec<String>,
}

const CALLS: [&str; 7] = [
    "place", "cancel", "send", "preview", "recover", "modify", "submit",
];

const READ_ONLY: [&str; 2] = ["get", "keys"];

fn exports_reach(rel: &str) -> bool {
    is_module_file(rel)
        && !["/spec.rs", "/shapes.rs", "/sign.rs"]
            .iter()
            .any(|f| rel.ends_with(f))
}

const NAMES: [&str; 7] = [
    "place_order",
    "cancel_order",
    "modify_order",
    "preview_order",
    "submit_order",
    "global_cancel",
    "OrderSpec",
];

pub fn derive(files: &[(String, String)]) -> Derived {
    let mut exported = BTreeSet::new();
    let mut elsewhere = BTreeSet::new();
    for (rel, text) in files {
        if !rel.starts_with("crates/") || !rel.ends_with(".rs") || rel.contains("/tests/") {
            continue;
        }
        if is_module_file(rel) {
            if exports_reach(rel) {
                exported.extend(fn_names(text, true));
            }
        } else {
            elsewhere.extend(fn_names(text, false));
        }
    }
    let mut anywhere: BTreeSet<String> = NAMES.iter().map(|s| s.to_string()).collect();
    let mut calls: BTreeSet<String> = CALLS.iter().map(|s| s.to_string()).collect();
    let mut methods = BTreeSet::new();
    for n in &exported {
        if n.contains('_') {
            anywhere.insert(n.clone());
        } else if !elsewhere.contains(n) {
            calls.insert(n.clone());
        } else if !READ_ONLY.contains(&n.as_str()) {
            methods.insert(n.clone());
        }
    }
    Derived {
        anywhere: anywhere.into_iter().collect(),
        calls: calls.into_iter().collect(),
        methods: methods.into_iter().collect(),
    }
}

impl Derived {
    pub fn fault(&self, text: &str) -> Option<String> {
        let t = tokens(text);
        if let Some(w) = t.iter().find(|w| self.anywhere.iter().any(|a| a == *w)) {
            return Some(w.clone());
        }
        if let Some(c) = self.calls.iter().find(|c| has_call(text, c)) {
            return Some(c.clone());
        }
        self.methods
            .iter()
            .find(|m| has_method_call(text, m))
            .cloned()
    }

    pub fn fault_except(&self, text: &str, allowed: &[&str]) -> Option<String> {
        let kept = without(text, allowed);
        self.fault(&kept)
    }
}
