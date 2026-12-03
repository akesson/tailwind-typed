#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass.rs");
    t.pass("tests/ui/pass_fmt_exprs.rs");
    t.compile_fail("tests/ui/fail_*.rs");
}
