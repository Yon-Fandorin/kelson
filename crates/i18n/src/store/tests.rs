use std::thread;

use super::store;
use crate::{Languages, language::stand_ins};

#[test]
fn a_panic_while_the_store_is_locked_does_not_stop_later_calls() {
    let panicked = thread::spawn(|| {
        let _locked = store();
        panic!("a panic while the store is locked");
    });

    assert!(panicked.join().is_err());

    let korean = Languages::new(["ko", "fi"]).unwrap().default_language();
    assert_eq!(stand_ins(korean), [korean]);
}
