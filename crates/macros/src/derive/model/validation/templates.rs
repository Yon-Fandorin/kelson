//! Checks that templates name existing fields and that public text exposes nothing private.

use syn::{LitStr, Member};

use super::super::{
    super::template::{Placeholder, Target, Template},
    Field, FieldOption, Normal,
};

// Checks that every placeholder in every template names a field, and that text shown to
// clients does not expose private fields, tuple fields, debug output, or pointer addresses.
pub fn check_templates(normal: &Normal, fields: &[Field]) -> syn::Result<()> {
    // Report missing fields before checking which ones clients can see.
    check_fields(fields, &normal.display, &normal.display_template)?;
    for (lit, template) in normal.message.iter().chain(&normal.help) {
        check_fields(fields, lit, template)?;
    }

    // An `Option` source is checked after public text, so that public text which names a source
    // is reported for that.
    if normal.is_internal() {
        return check_optional_source(fields, &normal.display, &normal.display_template);
    }

    match &normal.message {
        Some((lit, template)) => check_public(fields, lit, template, "`message`", "")?,
        None => check_public(
            fields,
            &normal.display,
            &normal.display_template,
            "the message",
            " Add `message = \"...\"` with text that is safe to show, or use the `Internal` kind.",
        )?,
    }

    if let Some((lit, template)) = &normal.help {
        check_public(fields, lit, template, "`help`", "")?;
    }

    check_optional_source(fields, &normal.display, &normal.display_template)
}

fn check_fields(fields: &[Field], lit: &LitStr, template: &Template) -> syn::Result<()> {
    for placeholder in &template.placeholders {
        find(fields, placeholder, lit)?;
    }

    Ok(())
}

fn check_public(
    fields: &[Field],
    lit: &LitStr,
    template: &Template,
    what: &str,
    hint: &str,
) -> syn::Result<()> {
    for placeholder in &template.placeholders {
        let field = find(fields, placeholder, lit)?;
        let problem = if placeholder.is_debug() {
            Some("uses debug formatting (`:?`)")
        } else if placeholder.is_pointer() {
            Some("uses pointer formatting (`:p`)")
        } else if matches!(field.member, Member::Unnamed(_)) {
            Some("uses a tuple field, which cannot be a translation argument; use a named field")
        } else if field.source {
            Some("uses the source error")
        } else if field.is_backtrace() {
            Some("uses a backtrace")
        } else if field.option == Some(FieldOption::Skip) {
            Some("uses a field marked `skip`")
        } else {
            None
        };

        if let Some(problem) = problem {
            return Err(syn::Error::new(
                lit.span(),
                format!(
                    "{what} is shown to clients but {problem} (`{{{}}}`).{hint}",
                    field.name()
                ),
            ));
        }
    }

    Ok(())
}

// Checks that the log message does not display an `Option` source, which has no `Display`.
// Without this check the compiler names a formatting helper of the generated code instead.
fn check_optional_source(fields: &[Field], lit: &LitStr, template: &Template) -> syn::Result<()> {
    for placeholder in &template.placeholders {
        let field = find(fields, placeholder, lit)?;
        if field.source && field.optional_type().is_some() && placeholder.is_display() {
            let name = field.name();

            return Err(syn::Error::new(
                lit.span(),
                format!(
                    "`{{{name}}}` is an `Option` source, which has no `Display`. Write \
                     `{{{name}:?}}`, or remove it because logs show the cause after the message"
                ),
            ));
        }
    }

    Ok(())
}

// Finds the field a placeholder names.
fn find<'f>(
    fields: &'f [Field],
    placeholder: &Placeholder,
    lit: &LitStr,
) -> syn::Result<&'f Field> {
    fields
        .iter()
        .find(|field| field.matches(&placeholder.target))
        .ok_or_else(|| {
            let message = match &placeholder.target {
                Target::Named(name) => format!("there is no field named `{name}`"),
                Target::Index(index) => format!("there is no field `{index}`"),
            };

            syn::Error::new(lit.span(), message)
        })
}
