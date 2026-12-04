use syntax::Source;

#[test]
fn examples_check_clean() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut srcs = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) == Some("mz") {
            srcs.push(Source::new(p.display().to_string(), std::fs::read_to_string(&p).unwrap()));
        }
    }
    let c = check::check_sources(srcs);
    let shown: Vec<String> = c.diags.iter().map(|d| d.to_string()).collect();
    assert!(c.diags.is_empty(), "{}", shown.join("\n\n"));
}
