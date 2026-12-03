// Scanned by the fixture's `@source "./scan"`, like legacy rsx in a real app.
fn legacy() -> Element {
    rsx! { span { class: "inlinetext whitespace-nowrap", "12" } }
}
// Inside tw! literals: ignored by the emission scan (these are the uses being checked).
const NEW: &str = tw!("whitespace-normal");
const NEW_FMT: String = tw_fmt!("{X} whitespace-pre");
