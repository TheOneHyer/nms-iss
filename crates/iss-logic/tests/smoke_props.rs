//! Proptest smoke test: proves the property-testing harness runs in this crate.

use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Any string survives a round-trip through its UTF-8 bytes unchanged.
    #[test]
    fn string_utf8_round_trip(s in any::<String>()) {
        let bytes = s.clone().into_bytes();
        let back = String::from_utf8(bytes).expect("bytes came from a valid String");
        prop_assert_eq!(back, s);
    }
}
