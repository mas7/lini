//! Pure word counter for the `word-count` guest. Whitespace-delimited UTF-8 token count —
//! deterministic, no `unwrap`. Shared by the guest and the host integration test's oracle.

/// Count whitespace-separated tokens in `text` (Unicode whitespace per `char::is_whitespace`).
#[must_use]
pub fn count_words(text: &str) -> u32 {
    text.split_whitespace().count() as u32
}
