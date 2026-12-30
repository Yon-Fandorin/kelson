use super::{OtlpConfig, ValidatedOtlp};

#[test]
fn normalizes_otlp_collector_addresses() {
    for (input, expected) in [
        ("http://Example.COM:4318/", "http://example.com:4318"),
        ("https://bücher.example/", "https://xn--bcher-kva.example"),
        // The signal paths follow the path, so it ends without a slash.
        ("http://localhost:4318/otlp", "http://localhost:4318/otlp"),
        ("http://localhost:4318/otlp/", "http://localhost:4318/otlp"),
        (
            "https://Example.com/a/é%20b@c//",
            "https://example.com/a/%C3%A9%20b@c",
        ),
        ("http://localhost//", "http://localhost"),
    ] {
        let settings = ValidatedOtlp::try_from(OtlpConfig::new("shop", input)).unwrap();
        assert_eq!(settings.endpoint, expected, "{input:?}");
    }
}

#[test]
fn only_plain_http_to_another_host_exposes_headers() {
    for (endpoint, exposed) in [
        ("http://collector:4318", true),
        ("http://10.0.0.5:4318/otlp", true),
        ("http://[2001:db8::1]:4318", true),
        ("http://localhost.example", true),
        ("https://collector.example", false),
        ("http://LOCALHOST:4318", false),
        ("http://shop.localhost", false),
        ("http://127.0.0.2:4318", false),
        ("http://[::1]:4318", false),
    ] {
        let settings = OtlpConfig::new("shop", endpoint).header("authorization", "token");
        let settings = ValidatedOtlp::try_from(settings).unwrap();
        assert_eq!(settings.exposes_headers, exposed, "{endpoint}");
    }

    let settings =
        ValidatedOtlp::try_from(OtlpConfig::new("shop", "http://collector:4318")).unwrap();
    assert!(!settings.exposes_headers);
}

#[test]
fn keeps_one_value_per_header_name_and_hides_it_from_debug_output() {
    let settings = OtlpConfig::new("shop", "http://localhost:4318")
        .header("Authorization", "first")
        .header("authorization", "secret-marker");
    assert!(!format!("{settings:?}").contains("secret-marker"));

    let headers = ValidatedOtlp::try_from(settings).unwrap().headers;
    assert!(!format!("{headers:?}").contains("secret-marker"));
    let values: Vec<_> = headers.iter().collect();
    let [(name, value)] = values.as_slice() else {
        panic!("expected one header, got {values:?}");
    };

    assert_eq!(name.as_str(), "authorization");
    assert_eq!(value.as_bytes(), b"secret-marker");
}
