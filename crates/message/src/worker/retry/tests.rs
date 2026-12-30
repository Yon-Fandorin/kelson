use super::*;
use crate::tests::SECOND;

#[test]
fn backoff_stays_in_the_upper_half_and_caps_at_six_hours() {
    let policy = DeliveryPolicy::default();
    let backoff = |attempt| delay(policy, attempt, Retry::Backoff).unwrap();
    assert_eq!(backoff(1), SECOND);
    assert!((4 * SECOND..=8 * SECOND).contains(&backoff(4)));
    assert!((Duration::from_hours(3)..=Duration::from_hours(6)).contains(&backoff(25)));
    assert_eq!(delay(policy, 26, Retry::Backoff), None);
    assert_eq!(delay(policy, 1, Retry::Never), None);
}
