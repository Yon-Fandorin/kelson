use crate::CommandId;

/// The result of submitting one command with a deduplication key.
/// A repeated submission returns `Submitted::Existing(id)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Submitted {
    /// The journal stored a new command and its key.
    Inserted(CommandId),

    /// The journal kept the original command and its schedule.
    Existing(CommandId),
}

impl Submitted {
    /// Returns the original command ID for either outcome, as in `receipt.id()`.
    #[must_use]
    pub fn id(self) -> CommandId {
        match self {
            Self::Inserted(id) | Self::Existing(id) => id,
        }
    }
}
