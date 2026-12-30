//! A `fluent-bundle` reference implementation for comparison with compiled translations.

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use kelson_i18n::Value;
use unic_langid::LanguageIdentifier;

// The files of one language in a bundle.
pub struct Reference {
    bundle: FluentBundle<FluentResource>,
    decimal_plurals: bool,
}

impl Reference {
    // Builds the bundle of the language `tag` from the files it has. `decimal_plurals` says
    // whether Fluent chooses the category of a number with a fraction as CLDR does there.
    pub fn new(tag: &str, files: &[&str], decimal_plurals: bool) -> Self {
        let locale: LanguageIdentifier = tag.parse().unwrap_or_default();
        let mut bundle = FluentBundle::new(vec![locale]);
        bundle.set_use_isolating(false);
        bundle
            .add_function("NUMBER", grouped)
            .expect("one function");
        for file in files {
            let file = file.strip_prefix('\u{feff}').unwrap_or(file);
            let resource = FluentResource::try_new(file.to_owned()).expect("a file that parses");
            bundle.add_resource(resource).expect("keys used once");
        }

        Self {
            bundle,
            decimal_plurals,
        }
    }

    // Returns the message `key` or its attribute, or `None` if Fluent reports a mistake.
    pub fn message(
        &self,
        key: &str,
        attribute: Option<&str>,
        values: &[(&str, Value<'_>)],
    ) -> Option<String> {
        let message = self.bundle.get_message(key)?;
        let pattern = match attribute {
            Some(attribute) => message.get_attribute(attribute)?.value(),
            None => message.value()?,
        };

        let mut args = FluentArgs::new();
        for (name, value) in values {
            args.set(*name, argument(value, self.decimal_plurals));
        }

        let mut errors = Vec::new();
        let text = self
            .bundle
            .format_pattern(pattern, Some(&args), &mut errors);

        errors.is_empty().then(|| text.into_owned())
    }
}

fn argument<'v>(value: &'v Value<'_>, decimal_plurals: bool) -> FluentValue<'v> {
    const MAX_EXACT: u64 = (1 << 53) - 1;

    match *value {
        Value::Integer(number) if number.unsigned_abs() <= MAX_EXACT => number.into(),
        Value::Integer(number) => number.to_string().into(),
        Value::Float(number) if number.fract() == 0.0 => number.into(),
        Value::Float(number) if decimal_plurals => {
            FluentValue::try_number(&number.to_string()).into_owned()
        },
        Value::Float(number) => number.to_string().into(),
        Value::Text(ref text) => text.as_ref().into(),
        _ => unreachable!("a value of another kind"),
    }
}

fn grouped<'a>(positional: &[FluentValue<'a>], named: &FluentArgs<'_>) -> FluentValue<'a> {
    let Some(value) = positional.first() else {
        return FluentValue::Error;
    };

    if !matches!(named.get("useGrouping"), Some(FluentValue::String(flag)) if flag == "true") {
        return value.clone();
    }

    let text = match value {
        FluentValue::Number(number) => number.as_string(),
        FluentValue::String(text) => text.as_ref().into(),
        _ => return value.clone(),
    };

    let (sign, unsigned) = text.split_at(usize::from(text.starts_with(['-', '+'])));
    let digits = match value {
        FluentValue::Number(_) => unsigned
            .split_once('.')
            .map_or(unsigned, |(whole, _)| whole),
        _ => unsigned,
    };

    if digits.len() <= 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.clone();
    }

    let mut written = sign.to_owned();
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            written.push(',');
        }

        written.push(digit);
    }

    written.push_str(&unsigned[digits.len()..]);

    written.into()
}
