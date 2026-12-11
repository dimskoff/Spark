//! Panics the engine catches on purpose.
//!
//! A panic hook runs before `catch_unwind` returns, so a hook that reports panics as fatal would show an error box for a panic
//! the engine turns into an ordinary error (a malformed model, say). [`caught`] marks such a call; the hook asks [`is_caught`].

use std::cell::Cell;

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f`; a panic becomes `Err(message)`. While `f` runs, [`is_caught`] is true on this thread.
pub fn caught<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    DEPTH.with(|d| d.set(d.get() + 1));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    DEPTH.with(|d| d.set(d.get() - 1));
    r.map_err(|payload| message(payload.as_ref()))
}

/// True while this thread runs inside [`caught`]: a panic now is turned into an error, not fatal.
pub fn is_caught() -> bool {
    DEPTH.with(|d| d.get() > 0)
}

/// The text of a panic payload.
pub fn message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caught_panic_is_marked_while_it_runs() {
        assert!(!is_caught());
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s = seen.clone();
        let prev = std::panic::take_hook();
        // The hook is global: other tests may panic at the same time, so only this panic counts.
        std::panic::set_hook(Box::new(move |info| {
            if message(info.payload()) == "bad file 7f3a" {
                s.store(is_caught(), std::sync::atomic::Ordering::SeqCst);
            }
        }));
        let r: Result<(), String> = caught(|| panic!("bad file 7f3a"));
        std::panic::set_hook(prev);
        assert_eq!(r.unwrap_err(), "bad file 7f3a");
        assert!(seen.load(std::sync::atomic::Ordering::SeqCst), "the hook must see the panic as caught");
        assert!(!is_caught());
    }
}
