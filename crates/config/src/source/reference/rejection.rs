// Why a reference could not be replaced.
pub struct Rejection {
    pub reason: &'static str,
    // The text of a `${NAME:?message}` reference.
    pub message: Option<String>,
}

impl From<&'static str> for Rejection {
    fn from(reason: &'static str) -> Self {
        Self {
            reason,
            message: None,
        }
    }
}
