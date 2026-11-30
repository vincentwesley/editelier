#![no_main]

use libfuzzer_sys::fuzz_target;

// A-COL-06: any bytes must parse or be rejected without a panic, and a parsed LUT must apply.
fuzz_target!(|data: &[u8]| {
    if let Ok(lut) = editelier_core::parse_cube(data) {
        let _ = lut.apply([0.5, f32::NAN, 2.0]);
    }
});
