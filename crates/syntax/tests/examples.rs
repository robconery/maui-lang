use syntax::{format::format, parse, Source};

#[test]
fn examples_parse_and_format_unchanged() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("mz") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let src = Source::new(path.display().to_string(), text.clone());
        let m = match parse(&src) {
            Ok(m) => m,
            Err(errs) => panic!("{}", errs.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")),
        };
        assert_eq!(format(&m), text, "formatting changed {}", path.display());
        n += 1;
    }
    assert!(n >= 5);
}
