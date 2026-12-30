//! Finds the value of a message as its file writes it, for the documentation of a variant.

// Returns the value that follows a key, without its indentation. The value goes on over indented
// lines, and over any line inside braces.
pub fn value_after(rest: &str) -> String {
    let rest = rest.split_once('=').map_or("", |(_, value)| value);
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut lines = Vec::new();
    for line in rest.lines() {
        let indented = line.starts_with(' ') || line.trim().is_empty();
        if !lines.is_empty() && depth == 0 && !indented {
            break;
        }

        lines.push(line);

        let mut escaped = false;
        for c in line.chars() {
            match c {
                // Braces in a string literal do not nest.
                '"' if depth > 0 && !escaped => quoted = !quoted,
                '{' if !quoted => depth += 1,
                '}' if !quoted => depth = depth.saturating_sub(1),
                _ => {},
            }

            escaped = quoted && c == '\\' && !escaped;
        }
    }

    let indent = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);
    let value: Vec<&str> = lines
        .iter()
        .enumerate()
        .map(|(number, line)| match number {
            0 => line.trim(),
            _ => line.get(indent..).unwrap_or_default().trim_end(),
        })
        .collect();

    value.join("\n").trim().to_owned()
}
