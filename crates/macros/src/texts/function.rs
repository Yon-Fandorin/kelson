//! Checks the arguments of `NUMBER` and finds its grouping options.

use fluent_syntax::{
    ast::{CallArguments, Expression, InlineExpression, NamedArgument, PatternElement},
    unicode::unescape_unicode_to_string,
};

pub const NAME: &str = "NUMBER";

// What `texts!` says where `NUMBER` gets text, whose branch Fluent would choose by name alone.
pub const TEXT_IN_NUMBER: &str = "`NUMBER` gets text here, from braces, quotes or a reference, \
                                  which no number branch matches; put the number or variable in \
                                  it directly";

const GROUPING: &str = "useGrouping";

// Languages that write `1,234,567` in CLDR 48, with a comma every three digits from four digits
// on. `useGrouping: "true"` writes that form, so only these exact tags accept it.
const COMMA_GROUPING: &[&str] = &[
    "am",
    "am-ET",
    "cy",
    "cy-GB",
    "en",
    "en-AU",
    "en-CA",
    "en-GB",
    "en-HK",
    "en-IE",
    "en-NZ",
    "en-PH",
    "en-PK",
    "en-SG",
    "en-US",
    "es-419",
    "es-DO",
    "es-GT",
    "es-HN",
    "es-MX",
    "es-NI",
    "es-PE",
    "es-PR",
    "es-SV",
    "es-US",
    "fil",
    "fil-PH",
    "ga",
    "ga-IE",
    "ja",
    "ja-JP",
    "km",
    "km-KH",
    "ko",
    "ko-KP",
    "ko-KR",
    "ms",
    "ms-MY",
    "ms-SG",
    "mt",
    "mt-MT",
    "sw",
    "sw-KE",
    "th",
    "th-TH",
    "zh",
    "zh-CN",
    "zh-HK",
    "zh-Hans",
    "zh-Hans-CN",
    "zh-Hant",
    "zh-Hant-HK",
    "zh-Hant-TW",
    "zh-MO",
    "zh-SG",
    "zh-TW",
];

// Checks one option of a `NUMBER` call in a file of the language `tag`.
pub fn check_option(option: &NamedArgument<&str>, tag: &str) -> Result<(), String> {
    let name = option.name.name;
    if name != GROUPING {
        return Err(format!(
            "NUMBER has no option `{name}`; only `{GROUPING}` is supported"
        ));
    }

    let flag = match option.value {
        InlineExpression::StringLiteral { value } => unescape_unicode_to_string(value),
        _ => "".into(),
    };

    match flag.as_ref() {
        "false" => Ok(()),
        "true" if COMMA_GROUPING.contains(&tag) => Ok(()),
        "true" => Err(format!(
            "kelson has not checked how `{tag}` groups digits; remove `{GROUPING}` or set it to \
             \"false\""
        )),
        _ => Err(format!(
            r#"NUMBER option `{GROUPING}` takes "true" or "false""#
        )),
    }
}

// Returns the name of the variable in `inline`, looking through braces and `NUMBER`.
pub fn variable<'a>(inline: &InlineExpression<&'a str>) -> Option<&'a str> {
    match inline {
        InlineExpression::VariableReference { id } => Some(id.name),
        InlineExpression::FunctionReference { arguments, .. } => {
            arguments.positional.first().and_then(variable)
        },
        InlineExpression::Placeable { expression } => match &**expression {
            Expression::Inline(inline) => variable(inline),
            Expression::Select { .. } => None,
        },
        _ => None,
    }
}

// Returns whether `NUMBER` gets text in place of a number from `value`.
pub fn holds_text(value: &InlineExpression<&str>) -> bool {
    match value {
        InlineExpression::Placeable { .. }
        | InlineExpression::StringLiteral { .. }
        | InlineExpression::MessageReference { .. }
        | InlineExpression::TermReference { .. } => true,
        InlineExpression::FunctionReference { arguments, .. } => {
            arguments.positional.first().is_some_and(holds_text)
        },
        _ => false,
    }
}

// Returns whether the arguments of a `NUMBER` call group digits.
pub fn groups(arguments: &CallArguments<&str>) -> bool {
    grouping_flag(arguments).is_some()
}

// Returns the first `useGrouping: "true"` of the `NUMBER` calls in `value`, as a part of the
// parsed text.
pub fn grouping_in<'a>(value: &InlineExpression<&'a str>) -> Option<&'a str> {
    match value {
        InlineExpression::Placeable { expression } => grouping_in_expression(expression),
        InlineExpression::FunctionReference { id, arguments } => (id.name == NAME)
            .then(|| grouping_flag(arguments))
            .flatten()
            .or_else(|| arguments.positional.iter().find_map(grouping_in)),
        InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => arguments.positional.iter().find_map(grouping_in),
        _ => None,
    }
}

fn grouping_in_expression<'a>(expression: &Expression<&'a str>) -> Option<&'a str> {
    match expression {
        Expression::Inline(inline) => grouping_in(inline),
        Expression::Select { selector, variants } => grouping_in(selector).or_else(|| {
            variants
                .iter()
                .flat_map(|variant| &variant.value.elements)
                .find_map(|element| match element {
                    PatternElement::Placeable { expression } => grouping_in_expression(expression),
                    PatternElement::TextElement { .. } => None,
                })
        }),
    }
}

// Returns the value of a `useGrouping: "true"` among `arguments`.
fn grouping_flag<'a>(arguments: &CallArguments<&'a str>) -> Option<&'a str> {
    arguments
        .named
        .iter()
        .filter(|option| option.name.name == GROUPING)
        .find_map(|option| match option.value {
            InlineExpression::StringLiteral { value }
                if unescape_unicode_to_string(value) == "true" =>
            {
                Some(value)
            },
            _ => None,
        })
}
