//! Maps each message kind to its helper attribute and route option.

// The kind of message a derive expands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    // A notification.
    Event,
    // A job.
    Command,
    // A call.
    Request,
}

impl Kind {
    // Returns the lowercase helper attribute name for the message kind.
    pub fn attribute(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Command => "command",
            Self::Request => "request",
        }
    }

    // Returns the route option name for the message kind.
    pub fn route(self) -> &'static str {
        match self {
            Self::Event | Self::Command => "topic",
            Self::Request => "method",
        }
    }
}
