use super::fits_output;

const MIB: usize = 1024 * 1024;

#[test]
fn a_message_limit_above_four_mib_raises_the_send_budget() {
    for (limit, buffered, bytes, fits) in [
        (100, 4 * MIB - 100, 100, true),
        (100, 4 * MIB - 99, 100, false),
        (8 * MIB, 0, 8 * MIB, true),
        (8 * MIB, 1, 8 * MIB, false),
        (8 * MIB, u32::MAX as usize, 1, false),
    ] {
        assert_eq!(
            fits_output(buffered as u32, bytes, limit),
            fits,
            "{limit} {buffered} {bytes}"
        );
    }
}
