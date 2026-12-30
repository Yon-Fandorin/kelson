//! Remote classification, restoration and disclosure.

use std::time::Duration;

use kelson_error::{CodedError, Error, Kind, RenderContext, Renderer, ResponseField};
use kelson_jsonrpc::{JsonRpcError, RemoteError};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "code", content = "args")]
enum OrderError {
    #[serde(rename = "order.missing")]
    Missing { id: u64 },
    #[serde(rename = "order.range")]
    Range { min: i128, max: u128 },
    #[serde(rename = "order.expired")]
    Expired,
}

#[test]
fn external_codes_ignore_kelson_shaped_data() {
    for kind in Kind::ALL.iter().copied() {
        assert_eq!(
            RemoteError::external(failure(i64::from(kind.grpc_code()))).peer_kind(),
            kind,
            "{kind}"
        );
    }

    for (code, kind) in [
        (-32601, Kind::Unimplemented),
        (-32602, Kind::InvalidArgument),
        (-32600, Kind::InvalidArgument),
        (-32700, Kind::InvalidArgument),
        (11, Kind::InvalidArgument),
        (2, Kind::Internal),
        (15, Kind::Internal),
        (-32050, Kind::Internal),
        // Truncating a wide JSON-RPC code to 32 bits would turn this into NotFound.
        (0x1_0000_0005, Kind::Internal),
    ] {
        let remote = RemoteError::external(failure(code));
        assert_eq!(remote.peer_kind(), kind, "{code}");
        assert_eq!(remote.peer_code(), None, "{code}");
        assert_eq!(remote.peer_retry_after(), None, "{code}");
        assert_eq!(remote.restore::<OrderError>(), None, "{code}");
    }
}

#[test]
fn restoration_checks_the_code_and_arguments() {
    let remote = RemoteError::kelson(failure(5));
    assert_eq!(remote.restore(), Some(OrderError::Missing { id: 12 }));
    assert_eq!(remote.propagate(), failure(5));

    for data in [
        json!({"code":"order.other","args":{"id":12}}),
        json!({"code":"order.missing","args":{"id":false}}),
        json!({"code":"order.missing"}),
    ] {
        let case = data.to_string();
        let error = JsonRpcError {
            data: Some(data),
            ..failure(5)
        };
        let restored = RemoteError::kelson(error).restore::<OrderError>();
        assert!(restored.is_none(), "{case}");
    }
}

#[test]
fn kelson_peer_accepts_other_code_styles() {
    for code in ["PAY-0042", "ORDER_NOT_FOUND", "404"] {
        let error = JsonRpcError {
            data: Some(json!({"code": code})),
            ..failure(5)
        };
        assert_eq!(
            RemoteError::kelson(error).peer_code().unwrap().as_str(),
            code
        );
    }
}

#[test]
fn malformed_peer_codes_are_ignored() {
    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(tag = "code")]
    enum AnyCode {
        #[serde(other)]
        Unknown,
    }

    for code in [
        "",
        "order missing",
        "order.",
        "order..missing",
        "order.x\nforged",
        "주문.x",
    ] {
        let error = JsonRpcError {
            data: Some(json!({"code": code})),
            ..failure(5)
        };
        let remote = RemoteError::kelson(error);
        assert_eq!(remote.peer_code(), None, "{code:?}");
        assert_eq!(remote.restore::<AnyCode>(), None, "{code:?}");
    }
}

#[test]
fn restoration_accepts_wide_integers_and_unit_variants() {
    let error = Error::new(Kind::NotFound, "order.range")
        .arg("min", -12_i128)
        .arg("max", u128::from(u64::MAX));
    let renderer = Renderer::new().include([ResponseField::Args]);
    let remote = RemoteError::kelson(JsonRpcError::render(
        &renderer,
        &error,
        &RenderContext::new(),
    ));
    assert_eq!(
        remote.restore(),
        Some(OrderError::Range {
            min: -12,
            max: u128::from(u64::MAX)
        })
    );

    let expired = JsonRpcError {
        data: Some(json!({"code": "order.expired"})),
        ..failure(5)
    };
    assert_eq!(
        RemoteError::kelson(expired).restore(),
        Some(OrderError::Expired)
    );
}

#[test]
fn restoring_rendered_fields_requires_the_server_to_include_args() {
    let context = RenderContext::new();
    let error = Error::new(Kind::NotFound, "order.missing").arg("id", 12);
    let renderer = Renderer::new();
    let hidden = RemoteError::kelson(JsonRpcError::render(&renderer, &error, &context));
    assert_eq!(hidden.restore::<OrderError>(), None);

    let renderer = renderer.include([ResponseField::Args]);
    let visible = RemoteError::kelson(JsonRpcError::render(&renderer, &error, &context));
    assert_eq!(visible.restore(), Some(OrderError::Missing { id: 12 }));
}

#[test]
fn display_and_debug_omit_peer_text_and_data() {
    for remote in [
        RemoteError::external(failure(5)),
        RemoteError::kelson(failure(5)),
    ] {
        for text in [
            format!("{remote}"),
            format!("{remote:?}"),
            format!("{remote:#?}"),
        ] {
            assert!(!text.contains("private"), "{text}");
            assert!(!text.contains("order.missing"), "{text}");
        }
    }
}

#[test]
fn conversion_hides_remote_details_and_preserves_backoff_only_for_overload() {
    for kind in Kind::ALL.iter().copied() {
        let remote = RemoteError::kelson(failure(i64::from(kind.grpc_code())));
        let expected = match kind {
            Kind::ResourceExhausted | Kind::Unavailable => Kind::Unavailable,
            Kind::DeadlineExceeded => Kind::DeadlineExceeded,
            _ => Kind::Internal,
        };

        assert_eq!(remote.peer_kind(), kind);
        assert_eq!(
            remote.peer_code().unwrap().as_str(),
            "order.missing",
            "{kind}"
        );
        assert_eq!(
            remote.peer_retry_after(),
            Some(Duration::from_millis(50)),
            "{kind}"
        );
        assert_eq!(remote.kind(), expected, "{kind}");
        assert_eq!(remote.code(), expected.default_code(), "{kind}");
        assert!(remote.args().is_empty(), "{kind}");
        assert_eq!(remote.public_message(), None, "{kind}");

        let local = Error::from(remote);
        assert_eq!(local.kind(), expected, "{kind}");
        assert_eq!(local.code(), expected.default_code(), "{kind}");
        assert!(local.is::<RemoteError>(), "{kind}");
        assert_eq!(
            local.retry_after(),
            (expected == Kind::Unavailable).then_some(Duration::from_millis(50)),
            "{kind}"
        );
        assert_eq!(
            format!("{local:#}"),
            format!("remote call failed ({})", kind.grpc_code()),
            "{kind}"
        );

        let text = format!("{local:?}");
        assert!(!text.contains("private"), "{text}");
        assert!(!text.contains("order.missing"), "{text}");
    }
}

#[test]
fn boxed_remote_errors_keep_their_classification_and_source_through_context() {
    let remote = RemoteError::kelson(failure(8));
    let boxed = Error::from_boxed(Box::new(remote));
    assert_eq!(boxed.kind(), Kind::Unavailable);
    assert!(boxed.is::<RemoteError>());
    let wrapped = boxed.context("checking order").into_boxed_dyn_error();
    let local = Error::from_boxed(wrapped);

    assert_eq!(local.kind(), Kind::Unavailable);
    assert_eq!(local.code(), Kind::Unavailable.default_code());
    assert_eq!(local.retry_after(), Some(Duration::from_millis(50)));
    assert_eq!(local.contexts(), ["checking order"]);
    let source = local.downcast_ref::<RemoteError>().unwrap();
    assert_eq!(source.clone().propagate(), failure(8));

    let rpc = JsonRpcError::render(&Renderer::new(), &local, &RenderContext::new());
    assert_eq!(rpc.message, Kind::Unavailable.default_message());
    assert_eq!(
        rpc.data,
        Some(json!({"code":"kelson.unavailable","retry_after_ms":50}))
    );
}

#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
#[test]
fn a_connection_reports_the_local_code_and_withholds_a_peer_deadline_retry_hint() {
    use kelson_jsonrpc::ConnectionError;

    let remote = RemoteError::kelson(failure(4));
    let connection = ConnectionError::from(remote);
    let local = Error::from_boxed(Box::new(connection));

    assert_eq!(local.kind(), Kind::DeadlineExceeded);
    assert_eq!(local.code(), Kind::DeadlineExceeded.default_code());
    assert_eq!(local.retry_after(), None);
    let Some(ConnectionError::Remote(peer)) = local.downcast_ref::<ConnectionError>() else {
        panic!("the original connection error was lost");
    };
    assert_eq!(peer.peer_retry_after(), Some(Duration::from_millis(50)));
    assert_eq!(peer.peer_code().unwrap().as_str(), "order.missing");
}

fn failure(code: i64) -> JsonRpcError {
    JsonRpcError {
        code,
        message: "private".into(),
        data: Some(json!({"code":"order.missing","args":{"id":12},"retry_after_ms":50})),
    }
}
