use std::collections::HashMap;

// The line of each key in a file, as a tree of the parts of the keys. An array index is a part.
// Lines by whole keys would copy a long key once for every value under it.
#[derive(Clone, Default)]
pub struct Lines {
    line: Option<u32>,
    children: HashMap<String, Self>,
}

impl Lines {
    // Records the line where the table of all settings starts, in a format that has one.
    #[cfg(any(feature = "json", feature = "yaml"))]
    pub fn set_start(&mut self, line: Option<u32>) {
        self.line = line;
    }

    // Records the line where the child `part` is written, and returns its subtree.
    pub fn child(&mut self, part: String, line: Option<u32>) -> &mut Self {
        let child = self.children.entry(part).or_default();
        child.line = line;

        child
    }

    pub fn get(&self, path: &[impl AsRef<str>]) -> Option<u32> {
        path.iter()
            .try_fold(self, |lines, part| lines.children.get(part.as_ref()))?
            .line
    }
}
