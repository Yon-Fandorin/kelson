// Finds the line of a byte offset in a text, from the offsets of its line endings.
pub struct LineIndex(Vec<usize>);

impl LineIndex {
    pub fn new(text: &str) -> Self {
        Self(text.match_indices('\n').map(|(end, _)| end).collect())
    }

    // Counts lines from 1. A line ending belongs to the line that it ends.
    pub fn line(&self, offset: usize) -> u32 {
        let line = self.0.partition_point(|end| *end < offset) + 1;

        u32::try_from(line).unwrap_or(u32::MAX)
    }
}
