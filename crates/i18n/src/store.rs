//! Storage for languages and lists that live until the program ends.

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::{Language, tag::Tag};

// What a `Language` refers to.
pub struct Entry {
    // The tag in its usual spelling.
    pub name: String,

    pub tag: Tag,

    // The tag of the first language of the list that this one is from.
    pub default: Tag,

    // What `stand_ins` returns after the first call.
    pub stand_ins: OnceLock<Box<[Language]>>,
}

// Each pair of a tag and a default has one entry. Lists with the same tags in the same order
// share a slice.
pub struct Store {
    entries: Vec<&'static Entry>,
    lists: Vec<&'static [Language]>,
}

impl Store {
    // Returns the entry for `tag` in a list whose default is `default`.
    pub fn entry(&mut self, tag: Tag, default: &Tag) -> &'static Entry {
        let found = self
            .entries
            .iter()
            .find(|entry| entry.tag == tag && entry.default == *default);
        if let Some(&entry) = found {
            return entry;
        }

        let entry = Box::leak(Box::new(Entry {
            name: tag.to_string(),
            tag,
            default: default.clone(),
            stand_ins: OnceLock::new(),
        }));
        self.entries.push(entry);

        entry
    }

    // Returns the list kept before that equals `languages`, or else keeps this one.
    pub fn list(&mut self, languages: Box<[Language]>) -> &'static [Language] {
        // Lists with equal tags have the same default, so their languages are the same too.
        if let Some(&list) = self.lists.iter().find(|&&list| list == languages.as_ref()) {
            return list;
        }

        let list = Box::leak(languages);
        self.lists.push(list);

        list
    }
}

// Locks the store.
pub fn store() -> MutexGuard<'static, Store> {
    static STORE: Mutex<Store> = Mutex::new(Store {
        entries: Vec::new(),
        lists: Vec::new(),
    });

    // A panic leaves both vectors whole, since each takes only finished items.
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
