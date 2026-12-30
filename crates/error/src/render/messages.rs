//! kelson's own messages in English and Korean, which stand beside the translations of the
//! application.

// The value of one of kelson's messages in one language.
#[derive(Clone, Copy)]
pub enum Wording {
    // The text.
    Text(&'static str),
    // The message of a kind, which an application may word anew.
    Kind(&'static str),
}

// How the table writes a value.
#[derive(Clone, Copy)]
enum Written {
    // The text in English and in Korean.
    Own([&'static str; 2]),
    // The message of a kind.
    Of(&'static str),
}

use Written::{Of, Own};

// A key with its value and help, the English text of each pair first.
type Row = (&'static str, Written, Option<[&'static str; 2]>);

// Returns the value and help of the message `key` in the language `language`, if kelson has
// them.
pub fn find(language: &str, key: &str) -> Option<(Wording, Option<&'static str>)> {
    let column = match language {
        "en" => 0,
        "ko" => 1,
        _ => return None,
    };

    let row = MESSAGES.binary_search_by_key(&key, |row| row.0).ok()?;
    let &(_, value, help) = MESSAGES.get(row)?;
    let value = match value {
        Own(texts) => Wording::Text(texts.get(column).copied()?),
        Of(kind) => Wording::Kind(kind),
    };

    Some((value, help.and_then(|texts| texts.get(column).copied())))
}

// Returns the key of kelson's message for an error with the message key `key` and the status
// `status`. It differs from `key` for the statuses that the message of the code does not fit. No
// file can write such a key, since `@` is not part of a Fluent identifier.
pub fn key_at(key: &str, status: u16) -> &str {
    match (key, status) {
        ("kelson-invalid_request", 405) => "kelson-invalid_request@405",
        ("kelson-invalid_request", 415) => "kelson-invalid_request@415",
        _ => key,
    }
}

// kelson's messages, sorted by key.
const MESSAGES: &[Row] = &[
    ("kelson-aborted", Of("kelson-kind-aborted"), None),
    (
        "kelson-already_exists",
        Of("kelson-kind-already_exists"),
        None,
    ),
    ("kelson-cancelled", Of("kelson-kind-cancelled"), None),
    (
        "kelson-deadline_exceeded",
        Of("kelson-kind-deadline_exceeded"),
        None,
    ),
    (
        "kelson-draining",
        Own(["The server is shutting down.", "서버를 종료하고 있습니다."]),
        Some(["Try again later.", "잠시 후 다시 시도해 주세요."]),
    ),
    (
        "kelson-failed_precondition",
        Of("kelson-kind-failed_precondition"),
        None,
    ),
    (
        "kelson-invalid_argument",
        Of("kelson-kind-invalid_argument"),
        None,
    ),
    (
        "kelson-invalid_request",
        Own([
            "The request is malformed.",
            "요청 형식이 올바르지 않습니다.",
        ]),
        Some(["Check the request format.", "요청 형식을 확인해 주세요."]),
    ),
    (
        "kelson-invalid_request@405",
        Own([
            "The request method is not allowed.",
            "허용되지 않는 요청 메서드입니다.",
        ]),
        Some(["Check the request method.", "요청 메서드를 확인해 주세요."]),
    ),
    (
        "kelson-invalid_request@415",
        Own([
            "The request content type is not supported.",
            "지원하지 않는 콘텐츠 형식입니다.",
        ]),
        Some([
            "Check the Content-Type header.",
            "Content-Type 헤더를 확인해 주세요.",
        ]),
    ),
    (
        "kelson-kind-aborted",
        Own([
            "The operation conflicted with another change. Try again.",
            "다른 변경 사항과 충돌했습니다. 다시 시도해 주세요.",
        ]),
        None,
    ),
    (
        "kelson-kind-already_exists",
        Own([
            "The resource already exists.",
            "이미 존재하는 리소스입니다.",
        ]),
        None,
    ),
    (
        "kelson-kind-cancelled",
        Own(["The operation was cancelled.", "작업이 취소되었습니다."]),
        None,
    ),
    (
        "kelson-kind-deadline_exceeded",
        Own(["The operation timed out.", "작업 시간이 초과되었습니다."]),
        None,
    ),
    (
        "kelson-kind-failed_precondition",
        Own([
            "The operation cannot be performed in the current state.",
            "현재 상태에서는 이 작업을 수행할 수 없습니다.",
        ]),
        None,
    ),
    (
        "kelson-kind-internal",
        Own(["An internal error occurred.", "내부 오류가 발생했습니다."]),
        None,
    ),
    (
        "kelson-kind-invalid_argument",
        Own(["The request is not valid.", "요청이 올바르지 않습니다."]),
        None,
    ),
    (
        "kelson-kind-not_found",
        Own([
            "The requested resource was not found.",
            "요청한 리소스를 찾을 수 없습니다.",
        ]),
        None,
    ),
    (
        "kelson-kind-permission_denied",
        Own([
            "You do not have permission to perform this operation.",
            "이 작업을 수행할 권한이 없습니다.",
        ]),
        None,
    ),
    (
        "kelson-kind-resource_exhausted",
        Own([
            "Too many requests. Try again later.",
            "요청이 너무 많습니다. 잠시 후 다시 시도해 주세요.",
        ]),
        None,
    ),
    (
        "kelson-kind-unauthenticated",
        Own(["Authentication is required.", "인증이 필요합니다."]),
        None,
    ),
    (
        "kelson-kind-unavailable",
        Own([
            "The service is temporarily unavailable. Try again later.",
            "일시적으로 서비스를 이용할 수 없습니다. 잠시 후 다시 시도해 주세요.",
        ]),
        None,
    ),
    (
        "kelson-kind-unimplemented",
        Own([
            "The operation is not supported.",
            "지원하지 않는 작업입니다.",
        ]),
        None,
    ),
    ("kelson-not_found", Of("kelson-kind-not_found"), None),
    (
        "kelson-payload_too_large",
        Own(["The request body is too large.", "요청 본문이 너무 큽니다."]),
        Some([
            "Reduce the size of the request body.",
            "요청 본문 크기를 줄여 주세요.",
        ]),
    ),
    (
        "kelson-permission_denied",
        Of("kelson-kind-permission_denied"),
        None,
    ),
    (
        "kelson-rate_limited",
        Own(["Too many requests.", "요청이 너무 많습니다."]),
        Some([
            "Wait before sending another request.",
            "잠시 후 다시 요청해 주세요.",
        ]),
    ),
    (
        "kelson-resource_exhausted",
        Of("kelson-kind-resource_exhausted"),
        None,
    ),
    (
        "kelson-status-400",
        Own(["Bad Request", "잘못된 요청"]),
        None,
    ),
    (
        "kelson-status-401",
        Own(["Unauthorized", "인증 필요"]),
        None,
    ),
    (
        "kelson-status-402",
        Own(["Payment Required", "결제 필요"]),
        None,
    ),
    ("kelson-status-403", Own(["Forbidden", "접근 금지"]), None),
    (
        "kelson-status-404",
        Own(["Not Found", "찾을 수 없음"]),
        None,
    ),
    (
        "kelson-status-405",
        Own(["Method Not Allowed", "허용되지 않는 메서드"]),
        None,
    ),
    (
        "kelson-status-406",
        Own(["Not Acceptable", "허용할 수 없는 응답 형식"]),
        None,
    ),
    (
        "kelson-status-407",
        Own(["Proxy Authentication Required", "프록시 인증 필요"]),
        None,
    ),
    (
        "kelson-status-408",
        Own(["Request Timeout", "요청 시간 초과"]),
        None,
    ),
    ("kelson-status-409", Own(["Conflict", "충돌"]), None),
    ("kelson-status-410", Own(["Gone", "삭제된 리소스"]), None),
    (
        "kelson-status-411",
        Own(["Length Required", "본문 길이 필요"]),
        None,
    ),
    (
        "kelson-status-412",
        Own(["Precondition Failed", "사전 조건 실패"]),
        None,
    ),
    (
        "kelson-status-413",
        Own(["Content Too Large", "본문 크기 초과"]),
        None,
    ),
    (
        "kelson-status-414",
        Own(["URI Too Long", "요청 URI 길이 초과"]),
        None,
    ),
    (
        "kelson-status-415",
        Own(["Unsupported Media Type", "지원하지 않는 미디어 타입"]),
        None,
    ),
    (
        "kelson-status-416",
        Own(["Range Not Satisfiable", "충족할 수 없는 범위"]),
        None,
    ),
    (
        "kelson-status-417",
        Own(["Expectation Failed", "요청 조건 충족 실패"]),
        None,
    ),
    (
        "kelson-status-418",
        Own(["I'm a teapot", "나는 찻주전자입니다"]),
        None,
    ),
    (
        "kelson-status-421",
        Own(["Misdirected Request", "잘못 전달된 요청"]),
        None,
    ),
    (
        "kelson-status-422",
        Own(["Unprocessable Content", "처리할 수 없는 본문"]),
        None,
    ),
    ("kelson-status-423", Own(["Locked", "잠긴 리소스"]), None),
    (
        "kelson-status-424",
        Own(["Failed Dependency", "선행 작업 실패"]),
        None,
    ),
    (
        "kelson-status-425",
        Own(["Too Early", "너무 이른 요청"]),
        None,
    ),
    (
        "kelson-status-426",
        Own(["Upgrade Required", "업그레이드 필요"]),
        None,
    ),
    (
        "kelson-status-428",
        Own(["Precondition Required", "사전 조건 필요"]),
        None,
    ),
    (
        "kelson-status-429",
        Own(["Too Many Requests", "과도한 요청"]),
        None,
    ),
    (
        "kelson-status-431",
        Own(["Request Header Fields Too Large", "요청 헤더 크기 초과"]),
        None,
    ),
    (
        "kelson-status-451",
        Own(["Unavailable For Legal Reasons", "법적 사유로 이용 불가"]),
        None,
    ),
    (
        "kelson-status-499",
        Own(["Client Closed Request", "클라이언트가 요청을 종료함"]),
        None,
    ),
    (
        "kelson-status-500",
        Own(["Internal Server Error", "내부 서버 오류"]),
        None,
    ),
    (
        "kelson-status-501",
        Own(["Not Implemented", "구현되지 않은 기능"]),
        None,
    ),
    (
        "kelson-status-502",
        Own(["Bad Gateway", "잘못된 게이트웨이 응답"]),
        None,
    ),
    (
        "kelson-status-503",
        Own(["Service Unavailable", "서비스 이용 불가"]),
        None,
    ),
    (
        "kelson-status-504",
        Own(["Gateway Timeout", "게이트웨이 시간 초과"]),
        None,
    ),
    (
        "kelson-status-505",
        Own(["HTTP Version Not Supported", "지원하지 않는 HTTP 버전"]),
        None,
    ),
    (
        "kelson-status-506",
        Own(["Variant Also Negotiates", "순환 콘텐츠 협상"]),
        None,
    ),
    (
        "kelson-status-507",
        Own(["Insufficient Storage", "저장 공간 부족"]),
        None,
    ),
    (
        "kelson-status-508",
        Own(["Loop Detected", "순환 참조 감지"]),
        None,
    ),
    (
        "kelson-status-510",
        Own(["Not Extended", "추가 확장 필요"]),
        None,
    ),
    (
        "kelson-status-511",
        Own(["Network Authentication Required", "네트워크 인증 필요"]),
        None,
    ),
    ("kelson-timeout", Of("kelson-kind-deadline_exceeded"), None),
    (
        "kelson-unauthenticated",
        Of("kelson-kind-unauthenticated"),
        Some(["Sign in and try again.", "로그인한 뒤 다시 시도해 주세요."]),
    ),
    ("kelson-unavailable", Of("kelson-kind-unavailable"), None),
    (
        "kelson-unimplemented",
        Of("kelson-kind-unimplemented"),
        None,
    ),
    (
        "kelson-validation_failed",
        Own([
            "One or more fields are not valid.",
            "올바르지 않은 입력값이 있습니다.",
        ]),
        Some([
            "Correct the fields listed in the response.",
            "응답에 표시된 항목을 수정해 주세요.",
        ]),
    ),
];

#[cfg(test)]
mod tests;
