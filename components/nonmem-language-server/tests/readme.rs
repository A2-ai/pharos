//! The README documents every diagnostic code the analysis can give.

#[test]
fn the_readme_lists_every_analysis_code() {
    let readme = include_str!("../README.md");
    for code in nonmem_analysis::diagnostics::Code::ALL {
        let row = format!("| `{}` |", code.as_str());
        assert!(
            readme.contains(&row),
            "README.md does not list {}",
            code.as_str()
        );
    }
}
