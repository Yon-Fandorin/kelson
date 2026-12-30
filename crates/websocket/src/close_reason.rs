// The two-byte code shares the 125-byte control payload with the reason.
pub fn close_reason(reason: &str) -> &str {
    &reason[..reason.floor_char_boundary(123)]
}
