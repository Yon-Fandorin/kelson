//! Generates the `CodedError` implementation and its code list.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::{Ident, LitStr, spanned::Spanned};

use super::{
    super::{
        model::{Field, FieldOption, Model, Normal, Spec, Variant},
        template::Template,
    },
    format_args::format_args,
    tokens::binding,
};

impl Model<'_> {
    pub fn coded_error_impl(&self) -> TokenStream {
        let header = self.header(&quote!(::kelson_error::CodedError));
        let code = self.per_variant("code", |_, normal| {
            let code = &normal.code;

            quote! { ::kelson_error::Code::new(#code) }
        });

        let kind = self.per_variant("kind", |_, normal| {
            let kind = &normal.kind;

            quote! { ::kelson_error::Kind::#kind }
        });

        let args = self.per_variant("args", |variant, normal| {
            if normal.is_internal() {
                return quote! { ::kelson_error::Args::new() };
            }

            // A field type supplied by macro_rules! can have a different hygiene context.
            let args = format_ident!("__kelson_args", span = Span::mixed_site());
            let pushes = variant
                .fields
                .iter()
                .filter(|field| field.is_arg())
                .map(|field| {
                    let name = field.name();
                    let binding = binding(field);

                    quote_spanned! {field.ty.span()=> #args.insert(#name, #binding); }
                });

            quote! {
                let mut #args = ::kelson_error::Args::new();
                #(#pushes)*
                #args
            }
        });

        let some_text = |template: &Template, fields: &[Field]| {
            let (format, values) = format_args(template, fields);

            quote! {
                ::core::option::Option::Some(::std::borrow::Cow::Owned(
                    ::std::format!(#format #(, #values)*)
                ))
            }
        };

        let public_message = self.per_variant("public_message", |variant, normal| {
            if normal.is_internal() {
                return quote! { ::core::option::Option::None };
            }

            let template = normal
                .message
                .as_ref()
                .map_or(&normal.display_template, |(_, template)| template);

            some_text(template, &variant.fields)
        });

        let help = self.per_variant("help", |variant, normal| match &normal.help {
            Some((_, template)) if !normal.is_internal() => some_text(template, &variant.fields),
            _ => quote! { ::core::option::Option::None },
        });

        let violations = self.per_variant("violations", |variant, _| {
            match variant.field_with(FieldOption::Violations) {
                Some(field) => {
                    let binding = binding(field);

                    quote! { ::core::option::Option::Some(#binding) }
                },
                None => quote! { ::core::option::Option::None },
            }
        });

        let retry_after = self.per_variant("retry_after", |variant, _| {
            match variant.field_with(FieldOption::RetryAfter) {
                Some(field) => {
                    let binding = binding(field);

                    quote! { ::core::option::Option::Some(*#binding) }
                },
                None => quote! { ::core::option::Option::None },
            }
        });

        let retry = self.per_variant("handler_retry", |_, normal| match normal.retry {
            Some(true) => quote! { ::kelson_error::Retry::Backoff },
            Some(false) => quote! { ::kelson_error::Retry::Never },
            None => {
                let kind = &normal.kind;

                quote! { ::kelson_error::Kind::#kind.handler_retry() }
            },
        });

        let status = self.per_variant("status", |_, normal| match &normal.status {
            Some(status) => quote! { #status },
            None => {
                let kind = &normal.kind;

                quote! { ::kelson_error::Kind::#kind.http_status() }
            },
        });

        let codes = self.codes_const();

        quote! {
            #header {
                fn code(&self) -> ::kelson_error::Code<'static> { #code }
                fn kind(&self) -> ::kelson_error::Kind { #kind }

                fn args(&self) -> ::kelson_error::Args { #args }
                fn public_message(&self) -> ::core::option::Option<::std::borrow::Cow<'_, str>> {
                    #public_message
                }
                fn help(&self) -> ::core::option::Option<::std::borrow::Cow<'_, str>> { #help }
                fn violations(&self) -> ::core::option::Option<&::kelson_error::Violations> {
                    #violations
                }

                fn retry_after(&self) -> ::core::option::Option<::core::time::Duration> {
                    #retry_after
                }
                fn handler_retry(&self) -> ::kelson_error::Retry { #retry }
                fn status(&self) -> u16 { #status }

                fn codes() -> &'static [::kelson_error::CodeInfo] {
                    #codes
                    CODES
                }
            }
        }
    }

    // Generates `const CODES: &[CodeInfo] = ..;` for the variants that are not transparent.
    fn codes_const(&self) -> TokenStream {
        let infos = self
            .variants
            .iter()
            .filter_map(|variant| match &variant.spec {
                Spec::Transparent => None,
                Spec::Normal(normal) => Some(code_info(normal, &variant.fields)),
            });

        quote! { const CODES: &[::kelson_error::CodeInfo] = &[#(#infos),*]; }
    }

    fn per_variant(
        &self,
        method: &str,
        body: impl Fn(&Variant, &Normal) -> TokenStream,
    ) -> TokenStream {
        let method = Ident::new(method, Span::call_site());

        self.arms(|variant| match &variant.spec {
            Spec::Transparent => {
                let binding = binding(&variant.fields[0]);

                quote! { ::kelson_error::CodedError::#method(#binding) }
            },
            Spec::Normal(normal) => body(variant, normal),
        })
    }
}

fn code_info(normal: &Normal, fields: &[Field]) -> TokenStream {
    let code = &normal.code;
    let kind = &normal.kind;
    let log_message = template_text(&normal.display);
    let mut info = quote! {
        ::kelson_error::CodeInfo::new(#code, ::kelson_error::Kind::#kind, #log_message)
    };

    if let Some(status) = &normal.status {
        info = quote! { #info.with_status(#status) };
    }

    if normal.is_internal() {
        return info;
    }

    if let Some((lit, _)) = &normal.message {
        let message = template_text(lit);
        info = quote! { #info.with_public_message(#message) };
    }

    if let Some((lit, _)) = &normal.help {
        let help = template_text(lit);
        info = quote! { #info.with_help(#help) };
    }

    let arg_names = fields
        .iter()
        .filter(|field| field.is_arg())
        .map(Field::name);

    quote! { #info.with_arg_names(&[#(#arg_names),*]) }
}

// Returns a template's text for the code list. Placeholders stay as written, including raw
// identifiers and format specs, and escaped braces (`{{`, `}}`) become single braces.
fn template_text(lit: &LitStr) -> String {
    lit.value().replace("{{", "{").replace("}}", "}")
}
