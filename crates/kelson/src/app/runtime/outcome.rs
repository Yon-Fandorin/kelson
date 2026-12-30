//! Combines failures in the order the supervisor observes them.

use super::super::error::RunError;

pub type Outcome = Result<(), RunError>;

pub fn combine(first: Outcome, second: Outcome) -> Outcome {
    let (first, second) = match (first, second) {
        (Err(first), Err(second)) => (first, second),
        (result, Ok(())) | (Ok(()), result) => return result,
    };

    let mut errors = match first {
        RunError::Multiple(errors) => errors,
        error => vec![error],
    };

    match second {
        RunError::Multiple(more) => errors.extend(more),
        error => errors.push(error),
    }

    Err(RunError::Multiple(errors))
}
