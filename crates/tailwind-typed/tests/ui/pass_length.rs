use tailwind_typed::{tw_px, tw_rem};

// A number that a const can hold, of the float type that is asked for.
const GAP_PX: f64 = tw_px!("--space-100");
const GAP_REM: f32 = tw_rem!("--space-100");
const GAP_USIZE: usize = tw_px!("--space-200") as usize;
// In const arithmetic.
const COLUMN_REM: f32 = 18.75;
const INNER_REM: f32 = COLUMN_REM - 2.0 * tw_rem!("--space-200");
pub const TEXT_PX: f32 = tw_px!("--text-sm",);

fn main() {
    assert_eq!(GAP_PX, 4.0);
    assert_eq!(GAP_REM, 0.25);
    assert_eq!(GAP_USIZE, 8);
    assert_eq!(INNER_REM, 17.75);
    assert_eq!(TEXT_PX, 14.0);
    // With nothing that asks for a type it is an f64.
    let px = tw_px!("--space-200");
    assert_eq!(px / 3.0, 8.0_f64 / 3.0);
}
