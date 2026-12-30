//! Groups digits in values displayed by a message.

// Returns `text` with a comma every three digits, or `None` if that writes none or `text` is not
// such digits. The digits after the point of a `number` stay as they are, and any other text must
// be digits alone, after a sign. `texts!` groups the numbers of the files the same way.
pub fn with_commas(text: &str, number: bool) -> Option<String> {
    const DIGITS_PER_GROUP: usize = 3;

    let (sign, unsigned) = text.split_at(usize::from(text.starts_with(['-', '+'])));
    let digits = match unsigned.split_once('.') {
        Some((whole, _)) if number => whole,
        _ => unsigned,
    };

    if digits.len() <= DIGITS_PER_GROUP || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let mut written = String::with_capacity(text.len() + digits.len() / DIGITS_PER_GROUP);
    written.push_str(sign);
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(DIGITS_PER_GROUP) {
            written.push(',');
        }

        written.push(digit);
    }

    written.push_str(&unsigned[digits.len()..]);

    Some(written)
}
