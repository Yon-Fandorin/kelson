//! Pins the check to Unicode's fixed set of 66 noncharacters.

use super::is_noncharacter;

#[test]
fn the_noncharacter_check_matches_exactly_the_66_unicode_noncharacters() {
    let mut expected: Vec<u32> = (0xfdd0..=0xfdef).collect();
    for plane in 0..=0x10 {
        expected.extend([(plane << 16) | 0xfffe, (plane << 16) | 0xffff]);
    }

    assert_eq!(expected.len(), 66);

    let found: Vec<u32> = (0..=u32::from(char::MAX))
        .filter_map(char::from_u32)
        .filter(|ch| is_noncharacter(*ch))
        .map(u32::from)
        .collect();
    assert_eq!(found, expected);
}
