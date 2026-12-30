#[path = "src/guard.rs"]
mod guard;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    println!("cargo:rerun-if-changed=../../crates");
    println!("cargo:rerun-if-changed=../../tests");
    let found = guard::scan(&root);
    if !found.is_empty() {
        for v in &found {
            println!(
                "cargo:warning=order call outside the engine: {}:{} uses {}",
                v.file.display(),
                v.line,
                v.pattern
            );
        }
        panic!("only the engine crate may call broker order functions");
    }
    let leaks = guard::paper_feature_outside_engine(&root);
    if !leaks.is_empty() {
        panic!("only the engine may turn on its paper-tests feature: {leaks:?}");
    }
    if let Err(e) = guard::library_test_is_paper_only(&root) {
        panic!("{e}");
    }
}
