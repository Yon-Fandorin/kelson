use super::{Target, Template};

#[test]
fn parses_templates() {
    let template = Template::parse("order {order_id} has {0:>3} items {{ok}} {x:?}").unwrap();
    let targets: Vec<_> = template
        .placeholders
        .iter()
        .map(|p| p.target.clone())
        .collect();
    assert_eq!(
        targets,
        [
            Target::Named("order_id".into()),
            Target::Index(0),
            Target::Named("x".into())
        ]
    );
    assert!(template.placeholders[2].is_debug());

    let rewritten = template.format_string(|p| match &p.target {
        Target::Named(n) => n.clone(),
        Target::Index(i) => format!("_{i}"),
    });

    assert_eq!(rewritten, "order {order_id} has {_0:>3} items {{ok}} {x:?}");
}

#[test]
fn parses_field_names_with_combining_marks() {
    let template = Template::parse("{x\u{301}}").unwrap();
    assert_eq!(
        template.placeholders[0].target,
        Target::Named("x\u{301}".into())
    );
}

#[test]
fn rejects_bom_in_field_names() {
    for text in [
        "{\u{feff}id}",
        "{\u{feff}é}",
        "{r#\u{feff}id}",
        "{ \u{feff}id:? }",
    ] {
        let error = Template::parse(text).unwrap_err();
        assert!(error.contains("only field names"), "{text:?}: {error}");
    }

    let template = Template::parse("\u{feff}{id}").unwrap();
    assert_eq!(template.pieces, ["\u{feff}", ""]);
    assert_eq!(template.placeholders[0].target, Target::Named("id".into()));
}

#[test]
fn rejects_repeated_raw_prefix() {
    let template = Template::parse("{r#type}").unwrap();
    assert_eq!(
        template.placeholders[0].target,
        Target::Named("type".into())
    );

    let error = Template::parse("{r#r#type}").unwrap_err();
    assert!(error.contains("only field names"), "{error}");
}

#[test]
fn rejects_bad_templates() {
    for (text, reason) in [
        ("open {", "unclosed"),
        ("close }", "unmatched"),
        ("{}", "has no name"),
        ("{:?}", "has no name"),
    ] {
        let error = Template::parse(text).unwrap_err();
        assert!(error.contains(reason), "{text}: {error}");
    }
}

#[test]
fn rejects_placeholders_with_extra_tokens_or_comments() {
    for text in ["{a.b}", "{a+b}", "{a/*x*/}"] {
        let error = Template::parse(text).unwrap_err();
        assert!(error.contains("only field names"), "{text}: {error}");
    }
}

#[test]
fn rejects_non_ascii_expressions() {
    for text in ["{é/**/}", "{é + 1}", "{é\u{200e}}"] {
        let error = Template::parse(text).unwrap_err();
        assert!(error.contains("only field names"), "{text:?}: {error}");
    }
}

#[test]
fn width_and_precision_cannot_capture_other_arguments() {
    for text in ["{n:>width$}", "{n:1$}", "{n:.*}", "{n:$>3.precision$}"] {
        let error = Template::parse(text).unwrap_err();
        assert!(error.contains("width and precision"), "{text}: {error}");
    }

    for text in ["{n:*>6}", "{n:$<6}", "{n:0>8.2}"] {
        let template = Template::parse(text).unwrap();
        assert_eq!(template.format_string(|_| "n".into()), text);
    }
}

#[test]
fn display_adapter_leaves_other_format_traits_alone() {
    let template = Template::parse("{n} {n:x>4} {n:#x} {n:b} {n:p} {n:?} {n:e}").unwrap();
    let display: Vec<_> = template
        .placeholders
        .iter()
        .map(|p| p.is_display())
        .collect();
    assert_eq!(display, [true, true, false, false, false, false, false]);
}
