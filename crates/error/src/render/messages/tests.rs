use super::{MESSAGES, Wording, find};
use crate::{Code, Kind, builtin, status::status_title};

#[test]
fn sorted_by_key_as_the_lookup_needs() {
    assert!(MESSAGES.windows(2).all(|pair| pair[0].0 < pair[1].0));
}

#[test]
fn has_every_built_in_code_and_kind_in_both_languages() {
    let codes = builtin::CODES
        .iter()
        .filter(|info| info.kind != Kind::Internal)
        .map(|info| Code::new(info.code).message_key());
    let kinds = Kind::ALL
        .iter()
        .map(|kind| format!("kelson-kind-{}", kind.as_str()));

    let statuses = builtin::CODES
        .iter()
        .map(|info| format!("kelson-status-{}", info.status));

    for key in codes.chain(kinds).chain(statuses) {
        for language in ["en", "ko"] {
            assert!(find(language, &key).is_some(), "{language}: {key}");
        }
    }

    assert!(find("ja", "kelson-kind-not_found").is_none());
    assert!(find("en", "kelson-kind-nothing").is_none());
}

#[test]
fn a_message_of_a_kind_that_others_stand_for_has_its_own_text() {
    for &(key, ..) in MESSAGES {
        let Some((Wording::Kind(kind), _)) = find("en", key) else {
            continue;
        };

        for language in ["en", "ko"] {
            let found = find(language, kind);
            assert!(
                matches!(found, Some((Wording::Text(_), None))),
                "{key}: {kind}"
            );
        }
    }
}

// An English request without a catalog gets the same text as one without a language.
#[test]
fn english_kinds_and_titles_are_those_of_a_render_without_a_language() {
    for kind in Kind::ALL {
        let key = format!("kelson-kind-{}", kind.as_str());
        let found = find("en", &key);
        assert!(
            matches!(found, Some((Wording::Text(text), None)) if text == kind.default_message()),
            "{key}"
        );
    }

    let mut titles = 0;
    for &(key, ..) in MESSAGES {
        let Some(status) = key.strip_prefix("kelson-status-") else {
            continue;
        };

        let title = status_title(status.parse().unwrap());
        assert!(
            matches!(find("en", key), Some((Wording::Text(text), None)) if text == title),
            "{key}"
        );
        titles += 1;
    }

    assert_eq!(titles, 41);
}

#[test]
fn korean_is_not_left_in_english() {
    for &(key, ..) in MESSAGES {
        let (Some((Wording::Text(english), _)), Some((Wording::Text(korean), _))) =
            (find("en", key), find("ko", key))
        else {
            continue;
        };

        assert_ne!(english, korean, "{key}");
    }
}
