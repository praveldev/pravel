//! U13: 17 imports.

use pravel::prelude::*;

/// Creates empty modules.
macro_rules! modules {
    ($($name:ident)+) => {$(
        /// Module without anything.
        #[module()]
        struct $name;
    )+};
}

modules!(M1 M2 M3 M4 M5 M6 M7 M8 M9 M10 M11 M12 M13 M14 M15 M16 M17);

/// Imports them all.
#[rustfmt::skip]
#[module(imports = [
    M1, M2, M3, M4, M5, M6, M7, M8, M9, M10, M11, M12, M13, M14, M15, M16, M17,
])]
struct Root;

/// Never runs.
fn main() {}
