use tailwind_typed::TwVariant;

#[derive(TwVariant)]
enum Bad {
    #[tw("font-medum")]
    Typo,
    Missing,
    Data(u8),
}

#[derive(TwVariant)]
struct NotEnum;

fn main() {}
