//! The probes in an application where no crate describes types: every answer is `None`.

// The probes need the extra reference: it is what puts the answer for a type without a description behind the other.
#![allow(clippy::needless_borrow)]

use pravel_core::__private::{PlainReturnType as _, ReturnProbe, SkipDescription as _, TypeProbe};

/// T-OA-21: without a describing crate, the probe finds nothing for any type, also through `Result`.
#[test]
fn without_a_describing_crate_every_probe_is_none() {
    assert!((&TypeProbe::<u8>::new()).__pravel_described().is_none());
    assert!(
        (&TypeProbe::<Vec<String>>::new())
            .__pravel_described()
            .is_none()
    );
    let result = ReturnProbe::<Result<u8, String>>::new();
    assert!((&result.__pravel_value()).__pravel_described().is_none());
    let plain = ReturnProbe::<u8>::new();
    assert!((&plain.__pravel_value()).__pravel_described().is_none());
}
