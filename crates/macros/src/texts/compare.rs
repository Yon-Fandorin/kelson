//! Compares each translation with the default language.

use super::{check::Usage, problems::Problems, translation::Translation};

// Compares the other languages with the default one, which is the first. `same_values` says that a
// translation must use every value of the default language.
pub fn languages(
    translations: &[Translation<'_>],
    usages: &[Usage<'_>],
    same_values: bool,
    problems: &mut Problems,
) {
    let mut languages = translations.iter().zip(usages);
    let Some((default, default_usage)) = languages.next() else {
        return;
    };

    for (translation, usage) in languages {
        compare(
            default,
            default_usage,
            translation,
            usage,
            same_values,
            problems,
        );
    }
}

// Reports what `translation` has that the default language does not, and what it lacks, which
// with `same_values` includes the values that a message leaves out.
fn compare(
    default: &Translation<'_>,
    default_usage: &Usage<'_>,
    translation: &Translation<'_>,
    usage: &Usage<'_>,
    same_values: bool,
    problems: &mut Problems,
) {
    let (tag, first) = (&translation.tag, &default.tag);
    for (&key, message) in &translation.messages {
        if !default.messages.contains_key(key) {
            problems.push(format!(
                "{}: `{key}` is not in `{first}`, the default language; add it there or remove it",
                translation.place(message.id)
            ));
            continue;
        }

        // The values of the default language are not all known after a mistake in it.
        if default_usage.incomplete.contains(key) {
            continue;
        }

        let (Some(values), Some(known)) = (usage.values.get(key), default_usage.values.get(key))
        else {
            continue;
        };

        for (&name, value) in values {
            if !known.contains_key(name) {
                let quoted: Vec<String> = known.keys().map(|field| format!("`${field}`")).collect();
                let listed = if quoted.is_empty() {
                    "no values".to_owned()
                } else {
                    quoted.join(", ")
                };

                problems.push(format!(
                    "{}: `{key}` uses `${name}`, which `{first}` does not have; `{first}` has \
                     {listed}",
                    translation.place(value.at)
                ));
            }
        }

        // After a mistake in the translation, it may seem to leave out a value that it has.
        if !same_values || usage.incomplete.contains(key) {
            continue;
        }

        for name in known.keys().filter(|&name| !values.contains_key(name)) {
            problems.push(format!(
                "{}: `{key}` leaves out `${name}`, which `{first}` has; use it, or remove \
                 `same_values` from `texts!`",
                translation.place(message.id)
            ));
        }
    }

    if translation.partial {
        return;
    }

    for (&key, message) in &default.messages {
        if !translation.messages.contains_key(key) {
            problems.push(format!(
                "{}: `{key}` has no `{tag}` translation; add `{key} = ..` to a file in the `{tag}` \
                 folder, or list `{tag}` in `partial`",
                default.place(message.id)
            ));
        }
    }
}
