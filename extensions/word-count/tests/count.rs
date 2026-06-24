//! Unit tests for the guest's pure word counter, independent of the wasm component boundary.
//! Used both by the guest and (mirrored) by the host integration test's oracle.

#[path = "../src/count.rs"]
mod count;
use count::count_words;

#[test]
fn counts_whitespace_separated_words() {
    assert_eq!(count_words(""), 0);
    assert_eq!(count_words("   \n\t  "), 0);
    assert_eq!(count_words("hello"), 1);
    assert_eq!(count_words("hello world"), 2);
    assert_eq!(count_words("  the  quick\tbrown\nfox  "), 4);
}

#[test]
fn markdown_punctuation_does_not_split_words() {
    // "# Title" -> ["#", "Title"] is 2 tokens by our whitespace rule; documents the contract.
    assert_eq!(count_words("# Title"), 2);
    assert_eq!(count_words("don't stop"), 2);
}
