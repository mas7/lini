//! `replace_case` — copy the case shape of a matched string onto a replacement (spec §3.2, FH-D4).

/// Apply the case shape of `matched` to `replacement`: all-upper, all-lower, or Title-case;
/// any other (mixed) shape leaves `replacement` unchanged.
///
/// "Title-case" here means the first alphabetic character of `matched` is uppercase and all
/// remaining alphabetic characters are lowercase (e.g. `"Foo"`, `"Hello"`). When `matched`
/// contains no alphabetic characters the replacement is returned as-is.
pub fn apply_case_of(matched: &str, replacement: &str) -> String {
    let letters: Vec<char> = matched.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        return replacement.to_string();
    }
    let all_upper = letters.iter().all(|c| c.is_uppercase());
    let all_lower = letters.iter().all(|c| c.is_lowercase());
    let title = letters[0].is_uppercase() && letters[1..].iter().all(|c| c.is_lowercase());
    if all_upper {
        replacement.to_uppercase()
    } else if all_lower {
        replacement.to_lowercase()
    } else if title {
        let mut out = String::new();
        for (i, c) in replacement.chars().enumerate() {
            if i == 0 {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
        }
        out
    } else {
        replacement.to_string()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn copies_case_shape() {
        assert_eq!(apply_case_of("FOO", "bar"), "BAR"); // all-upper
        assert_eq!(apply_case_of("foo", "BAR"), "bar"); // all-lower
        assert_eq!(apply_case_of("Foo", "bar"), "Bar"); // title
        assert_eq!(apply_case_of("fOo", "bar"), "bar"); // mixed → unchanged
    }
}
