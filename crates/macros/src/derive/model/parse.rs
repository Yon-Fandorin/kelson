//! Builds the model of an error type from its definition.

use proc_macro2::Span;
use syn::{Attribute, Data, DeriveInput, Fields, Ident, LitStr, ext::IdentExt, spanned::Spanned};

use super::{
    super::{code_style::CodeStyle, names, template::Template},
    Model, Normal, Spec, Style, Variant,
    diagnostics::Errors,
    options::{parse_fields, parse_options, parse_type_options},
    validation::{
        check_markers, check_templates, check_transparent, check_unique_codes, code_constant,
        resolve_code, resolve_prefix,
    },
};

impl<'a> Model<'a> {
    pub fn parse_with_style(input: &'a DeriveInput, style: CodeStyle) -> syn::Result<Self> {
        if let Some(param) = input.generics.params.first() {
            return Err(syn::Error::new(
                param.span(),
                "`#[derive(Error)]` does not support generic types: `?` cannot recognize their \
                 instances. Use a concrete type, or implement `CodedError` by hand and convert \
                 with `kelson_error::Error::from_coded(e)`",
            ));
        }

        match &input.data {
            Data::Enum(data) => {
                if data.variants.is_empty() {
                    return Err(syn::Error::new(
                        input.ident.span(),
                        "an error enum needs at least one variant",
                    ));
                }

                let options = parse_type_options(&input.attrs)?;
                let prefix = resolve_prefix(options.prefix.as_ref(), &input.ident)?;

                let mut errors = Errors::default();
                let mut variants = Vec::new();
                for variant in &data.variants {
                    let name = names::snake_case(&variant.ident.unraw().to_string());
                    let code = style.code(&prefix, &name, options.prefix.is_some());
                    match parse_variant(
                        Some(variant.ident.clone()),
                        &variant.fields,
                        &variant.attrs,
                        options.kind.as_ref(),
                        Some(code),
                        variant.span(),
                    ) {
                        Ok(parsed) => variants.push(parsed),
                        Err(error) => errors.push(error),
                    }
                }

                errors.finish()?;
                check_unique_codes(&variants)?;

                Ok(Self {
                    input,
                    variants,
                    helpers: options.helpers,
                })
            },
            Data::Struct(data) => {
                let variant =
                    parse_variant(None, &data.fields, &input.attrs, None, None, input.span())?;

                Ok(Self {
                    input,
                    variants: vec![variant],
                    helpers: false,
                })
            },
            Data::Union(_) => Err(syn::Error::new(input.span(), "unions are not supported")),
        }
    }
}

fn parse_variant(
    ident: Option<Ident>,
    fields: &Fields,
    attrs: &[Attribute],
    default_kind: Option<&Ident>,
    derived_code: Option<String>,
    span: Span,
) -> syn::Result<Variant> {
    let style = match fields {
        Fields::Named(_) => Style::Named,
        Fields::Unnamed(_) => Style::Tuple,
        Fields::Unit => Style::Unit,
    };

    let (what, example) = if ident.is_some() {
        ("variant", r#"`#[error(NotFound, "order not found")]`"#)
    } else {
        (
            "struct",
            r#"`#[error(NotFound, "order not found", code = "order.not_found")]`"#,
        )
    };

    let (attr_span, options) = parse_options(attrs, span, what, example)?;
    let fields = parse_fields(fields, options.transparent)?;

    if options.transparent {
        check_transparent(
            options.has_other_options(),
            ident.as_ref(),
            &fields,
            attr_span,
            span,
        )?;

        return Ok(Variant {
            ident,
            style,
            fields,
            spec: Spec::Transparent,
            span,
        });
    }

    let display = options.display.ok_or_else(|| {
        syn::Error::new(attr_span, format!("add a message, for example {example}"))
    })?;

    let kind = options
        .kind
        .or_else(|| default_kind.cloned())
        .ok_or_else(|| syn::Error::new(attr_span, format!("add a kind, for example {example}")))?;
    let code = resolve_code(options.code, derived_code, attr_span)?;

    let template = |lit: &LitStr| {
        Template::parse(&lit.value()).map_err(|message| syn::Error::new(lit.span(), message))
    };

    let optional_template = |lit: Option<LitStr>| {
        lit.map(|lit| template(&lit).map(|parsed| (lit, parsed)))
            .transpose()
    };

    let display_template = template(&display)?;
    let normal = Normal {
        kind,
        code,
        constant: code_constant(ident.as_ref(), span),
        display,
        display_template,
        message: optional_template(options.message)?,
        help: optional_template(options.help)?,
        retry: options.retry,
        status: options.status,
    };

    check_templates(&normal, &fields)?;
    check_markers(&fields, span)?;

    Ok(Variant {
        ident,
        style,
        fields,
        spec: Spec::Normal(Box::new(normal)),
        span,
    })
}
