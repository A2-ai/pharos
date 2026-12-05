use super::*;

fn paths(text: &str) -> Vec<String> {
    let a = Analysis::new(text);
    links(&a)
        .into_iter()
        .map(|l| {
            assert_eq!(a.text()[l.range.clone()], l.path);
            l.path
        })
        .collect()
}

#[test]
fn data_table_and_estimation_files_are_links() {
    let text = "$PROBLEM x\n$DATA ../data/run1.csv IGNORE=@\n$EST METHOD=1 MSFO=run1.msf FILE='run1 est.ext'\n\
                $TABLE ID FILE=sdtab1 NOPRINT\n$TABLE ID NOPRINT\n";
    assert_eq!(
        paths(text),
        ["../data/run1.csv", "run1.msf", "run1 est.ext", "sdtab1"]
    );
    assert_eq!(
        paths("$PROBLEM x\n$DATA \"my data.csv\"\n"),
        ["my data.csv"]
    );
    assert_eq!(paths("$PROBLEM x\n$ESTIM FILE=a.ext\n"), ["a.ext"]);
}

#[test]
fn records_without_a_file_have_no_link() {
    assert!(paths("$PROBLEM x\n$DATA IGNORE=@\n$EST METHOD=1\n$TABLE ID\n").is_empty());
}
