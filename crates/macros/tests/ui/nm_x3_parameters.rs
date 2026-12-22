//! NM-X3: a parameter and a generic one.

/// Never runs.
#[pravel::main]
async fn main<T>(value: T) {
    drop(value);
}
