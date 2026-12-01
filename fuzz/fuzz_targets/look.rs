#![no_main]

use libfuzzer_sys::fuzz_target;

// U3: any bytes must parse or be rejected without a panic, and a parsed look must write back out.
fuzz_target!(|data: &[u8]| {
    if let Ok(look) = editelier_core::LookFile::from_json(data) {
        assert!(look.to_json().is_ok());
    }
});
