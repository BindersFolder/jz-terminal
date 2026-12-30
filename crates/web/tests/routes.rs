#[path = "common/router.rs"]
#[allow(dead_code)]
mod router;

#[test]
fn the_routes_are_these_and_no_other() {
    let mut found: Vec<String> = router::all().into_iter().map(|r| r.path).collect();
    found.sort();
    let mut want: Vec<String> = include_str!("routes.txt")
        .lines()
        .map(str::to_string)
        .collect();
    want.sort();
    assert_eq!(found, want);
}
