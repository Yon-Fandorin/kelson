pub fn format_key<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    parts
        .map(|part| {
            if part.is_empty()
                || part.contains(['.', '"', '\\'])
                || part.chars().any(char::is_control)
            {
                format!("{part:?}")
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}
