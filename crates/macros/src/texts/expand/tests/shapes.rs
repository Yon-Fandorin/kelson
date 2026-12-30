//! The shapes that translation tools write and the examples of the Fluent guide compile.

use quote::quote;

use super::support::Package;

fn assert_accepted_in(tag: &str, text: &str) {
    let path = format!("locales/{tag}/app.ftl");
    let package = Package::new(&[(&path, text)]);
    let errors = package.errors_with(quote!(::kelson_i18n; "locales", [#tag]));

    assert!(errors.is_empty(), "{tag}: {errors:?}");
}

// The guide's examples of `DATETIME`, other `NUMBER` options and attributes are left out, since
// texts support none of them.
#[test]
fn the_examples_of_the_fluent_guide_compile() {
    assert_accepted_in(
        "en",
        r#"
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0.

### Localization for server-side strings

## Global phrases shared across pages

hello = Hello, world!
multi = Text can also span multiple lines
    as long as each new line is indented
    by at least one space.
block =
    Sometimes it's more readable to format
    multiline text as a "block".
blank-lines =

    The blank line above this line is ignored.

    The blank line above this line is preserved.
leading-spaces =     This message's value starts with the word "This".
opening-brace = This message features an opening curly brace: {"{"}.
closing-brace = This message features a closing curly brace: {"}"}.
blank-is-preserved = {"    "}This message starts with 4 spaces.
leading-bracket =
    This message has an opening square bracket
    at the beginning of the third line:
    {"["}.
literal-quote1 = Text in {"\""}double quotes{"\""}.
privacy-label = Privacy{"\u00A0"}Policy
which-dash2 = It's a dash{"\u2014"}or is it?
tears-of-joy1 = {"\U01F602"}

# $title (String) - The title of the bookmark to remove.
remove-bookmark = Really remove { $title }?
menu-save = Save
help-menu-save = Click { menu-save } to save the file.
-brand-name = Firefox
installing = Installing { -brand-name }.
-https = https://{ $host }
visit = Visit { -https(host: "example.com") } for more information.
welcome = Welcome, { $user }!
unread-emails = { $user } has { $email-count } unread emails.
emails =
    { $unreadEmails ->
        [one] You have one unread email.
       *[other] You have { $unreadEmails } unread emails.
    }
emails2 = You have { NUMBER($unreadEmails) } unread emails.
liked-count = { $num ->
        [0]     No likes yet.
        [one]   One person liked your message
       *[other] { $num } people liked your message
    }
liked-count2 = { NUMBER($num) ->
        [0]     No likes yet.
        [one]   One person liked your message
       *[other] { $num } people liked your message
    }
"#,
    );
    assert_accepted_in(
        "pl",
        r#"
-brand-name =
    { $case ->
       *[nominative] Firefox
        [locative] Firefoksie
    }
about = Informacje o { -brand-name(case: "locative") }.
update-successful = { -brand-name } został pomyślnie zaktualizowany.
"#,
    );
    assert_accepted_in(
        "pl",
        r#"
-brand-name = Aurora
    .gender = feminine
update-successful =
    { -brand-name.gender ->
        [masculine] { -brand-name } został zaktualizowany.
        [feminine] { -brand-name } została zaktualizowana.
       *[other] Program { -brand-name } został zaktualizowany.
    }
"#,
    );
}

// Pontoon writes files in these forms for Firefox translations.
#[test]
fn the_shapes_of_translation_tools_compile() {
    let comments = "# Variables:\n#   $count (Number) - The number of tabs.\n";
    let counted = |keys: &str| format!("{comments}tabs-close =\n    {{ $count ->\n{keys}    }}\n");
    for (tag, keys) in [
        (
            "en-US",
            "        [1] Close tab\n       *[other] Close { $count } tabs\n",
        ),
        (
            "fr",
            "        [one] Fermer l’onglet\n       *[other] Fermer { $count } onglets\n",
        ),
        (
            "pt-BR",
            "        [0] Nenhuma aba\n        [one] { $count } aba\n       *[other] { $count } abas\n",
        ),
        ("ko", "       *[other] 탭 { $count }개 닫기\n"),
        (
            "ko",
            "        [one] 탭 닫기\n       *[other] 탭 { $count }개 닫기\n",
        ),
        // The default branch of Russian is `many`, and there is no `other`.
        (
            "ru",
            "        [1] Закрыть вкладку\n        [one] Закрыть { $count } вкладку\n        \
             [few] Закрыть { $count } вкладки\n       *[many] Закрыть { $count } вкладок\n",
        ),
        (
            "de",
            "        [one] Tab schließen\n       *[other] { $count } Tabs schließen\n",
        ),
    ] {
        assert_accepted_in(tag, &counted(keys));
    }

    // A term may have cases, and a selector may stand in the middle of a line.
    assert_accepted_in(
        "ru",
        "-brand =\n    { $case ->\n       *[nominative] Kelson\n        [genitive] Kelson’а\n    }\n\
         about = О { -brand(case: \"genitive\") }\n\
         found = Найдено: { $count ->\n        [one] { $count } файл\n        \
         [few] { $count } файла\n       *[many] { $count } файлов\n    }.\n",
    );
    // A file may have Windows line endings, a byte order mark, an empty value and a comment without
    // a space after it.
    assert_accepted_in(
        "en",
        "\u{feff}##\r\n\r\nempty = { \"\" }\r\nlines =\r\n    One\r\n    Two\r\n",
    );
}
