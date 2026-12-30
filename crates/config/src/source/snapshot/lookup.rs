use std::{borrow::Cow, collections::HashMap, iter};

use figment::{
    Figment,
    value::{Dict, Tag, Value},
};

use super::resolve::{Origin, resolve_value};
use crate::{
    Diagnostic, diagnostic,
    source::{key::format_key, lines::Lines, reference::References},
    validation::Failure,
};

const MERGED: &str = "merged settings";

pub struct Snapshot {
    // The table of all settings. No input gives its tag, so it has no origin of its own.
    pub root: Value,
    origins: HashMap<Tag, Origin>,
    lines: HashMap<String, Lines>,
    // The file that the load read, if it read exactly one.
    only_file: Option<Origin>,
    // The text of each value that the field's type reads, by its keys: a string that was one
    // reference, after it is replaced, and an unquoted variable as written.
    pub texts: HashMap<Vec<String>, String>,
}

impl Snapshot {
    // Keeps `${` as ordinary text without `references`. `written` holds the dotted key and the text
    // of each unquoted variable, by its name.
    pub fn new(
        layers: Figment,
        mut references: Option<References<'_>>,
        lines: HashMap<String, Lines>,
        written: &HashMap<&str, (String, String)>,
    ) -> Result<Self, Diagnostic> {
        let Ok(root @ Value::Dict(..)) = layers.find_value("") else {
            return Err(diagnostic::new(MERGED, "", "cannot merge inputs"));
        };

        // `lines` has an entry for each file that the load read, also one without settings.
        let only_file = lines
            .keys()
            .next()
            .filter(|_| lines.len() == 1)
            .map(|name| Origin {
                name: name.clone(),
                file: true,
            });

        let mut snapshot = Self {
            root,
            origins: HashMap::new(),
            lines,
            only_file,
            texts: HashMap::new(),
        };

        let mut path = Vec::new();
        if let Err(rejection) = resolve_value(
            &mut snapshot.root,
            &mut path,
            &mut references,
            &layers,
            &mut snapshot.origins,
            written,
            &mut snapshot.texts,
        ) {
            // `resolve_value` leaves the path of the value that failed.
            let mut error = snapshot.diagnose(&path, rejection.reason);
            error.message = rejection.message;

            return Err(error);
        }

        Ok(snapshot)
    }

    pub fn section_names(&self) -> impl Iterator<Item = &str> {
        self.root
            .as_dict()
            .into_iter()
            .flat_map(Dict::keys)
            .map(String::as_str)
    }

    pub fn section(&self, name: &str) -> Result<Cow<'_, Value>, Diagnostic> {
        let section = self
            .root
            .as_dict()
            .and_then(|sections| sections.get(name))
            .ok_or_else(|| {
                diagnostic::new(MERGED, format_key(iter::once(name)), "missing section")
            })?;

        // Read an empty file section like TOML's `[shop]` while keeping the null for `extract`.
        if let Value::Empty(tag, _) = section
            && self.origins.get(tag).is_some_and(|origin| origin.file)
        {
            return Ok(Cow::Owned(Value::Dict(*tag, Dict::new())));
        }

        Ok(Cow::Borrowed(section))
    }

    // Only a file can point to a table where the user can add the missing key.
    pub fn missing_key(&self, table: &[String], field: &str) -> Diagnostic {
        let key = format_key(table.iter().map(String::as_str).chain(iter::once(field)));
        let origin = if table.is_empty() {
            self.root_origin()
        } else {
            self.root
                .find_ref(table)
                .filter(|value| matches!(value, Value::Dict(..) | Value::Empty(..)))
                .and_then(|value| self.single_origin(value))
        };

        let file = origin.filter(|origin| origin.file);

        self.diagnostic_at(file, table, key, "missing required key")
    }

    pub fn validation_error(&self, failure: Failure) -> Diagnostic {
        let collection = failure
            .collection_depth
            .and_then(|depth| failure.keys.get(..depth));
        let mut error = self.diagnose(collection.unwrap_or(&failure.keys), failure.reason);
        error.message = failure.message;

        // Arrays are replaced as a unit. Validation may traverse them in a different order.
        if collection.is_some() {
            error.collection = Some(error.key);
            error.key = format_key(failure.keys.iter().map(String::as_str));
        }

        error
    }

    // `path` starts at the top of the settings, and an empty one is the table of all settings.
    pub fn diagnose(&self, path: &[impl AsRef<str>], reason: &'static str) -> Diagnostic {
        let key = format_key(path.iter().map(AsRef::as_ref));

        self.diagnostic_at(self.origin(path), path, key, reason)
    }

    fn diagnostic_at(
        &self,
        origin: Option<&Origin>,
        path: &[impl AsRef<str>],
        key: String,
        reason: &'static str,
    ) -> Diagnostic {
        let Some(origin) = origin else {
            return diagnostic::new(MERGED, key, reason);
        };

        let mut error = diagnostic::new(&origin.name, key, reason);
        if origin.file
            && let Some(lines) = self.lines.get(&origin.name)
        {
            error.line = lines.get(path);
        }

        error
    }

    pub fn setting_origin(&self, path: &[&str]) -> Option<&str> {
        let origin = self.origin(path)?;

        (!origin.file).then_some(&origin.name)
    }

    fn origin(&self, path: &[impl AsRef<str>]) -> Option<&Origin> {
        if path.is_empty() {
            return self.root_origin();
        }

        self.single_origin(self.root.find_ref(path)?)
    }

    // A table's tag identifies its last contributor, which may have supplied only a sibling.
    // Separate calls within one layer can have different tags.
    fn single_origin(&self, value: &Value) -> Option<&Origin> {
        let origin = self.origins.get(&value.tag())?;
        if let Value::Dict(_, fields) = value
            && !self.all_from(fields, origin)
        {
            return None;
        }

        Some(origin)
    }

    // No input gives the tag of the table of all settings, so its fields tell where it is from.
    // Without fields, it is from the only file that the load read.
    fn root_origin(&self) -> Option<&Origin> {
        let fields = self.root.as_dict()?;
        let Some(first) = fields.values().next() else {
            return self.only_file.as_ref();
        };

        let origin = self.single_origin(first)?;

        self.all_from(fields, origin).then_some(origin)
    }

    fn all_from(&self, fields: &Dict, origin: &Origin) -> bool {
        fields
            .values()
            .all(|field| self.single_origin(field) == Some(origin))
    }
}
