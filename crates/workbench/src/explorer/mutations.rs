//! Pure name-validation for file-system entry names.
//!
//! Name validation is intentionally kept separate from the workspace mutation
//! methods so it can be tested without a filesystem and reused by any UI widget
//! (inline rename editor, new-file dialog, etc.).

use thiserror::Error;

/// Maximum byte length for a single file or directory name.
pub const MAX_NAME_LEN: usize = 255;

/// The reason a proposed entry name is invalid.
#[derive(Debug, Error, PartialEq, Eq, Clone)]
pub enum NameError {
    /// The name is empty (zero bytes).
    #[error("name must not be empty")]
    Empty,
    /// The name consists entirely of whitespace.
    #[error("name must not be whitespace-only")]
    Whitespace,
    /// The name contains a path separator (`/` or `\`).
    #[error("name must not contain a path separator (`/` or `\\`)")]
    Separator,
    /// The name is a reserved pseudo-path (`.` or `..`).
    #[error("name must not be `.` or `..`")]
    Reserved,
    /// The name contains a NUL byte (`\0`).
    #[error("name must not contain a NUL byte")]
    NulByte,
    /// The name exceeds [`MAX_NAME_LEN`] bytes.
    #[error("name exceeds the {MAX_NAME_LEN}-byte limit")]
    TooLong,
}

/// Validate a proposed file or directory name (NOT a full path).
///
/// A valid name:
/// - is non-empty and not whitespace-only,
/// - contains no `/`, `\`, or NUL (`\0`) characters,
/// - is not `.` or `..`,
/// - is at most [`MAX_NAME_LEN`] bytes long.
///
/// Returns `Ok(())` when the name may safely be passed to
/// [`Workspace::create_file`], [`Workspace::create_dir`], or
/// [`Workspace::rename`].
///
/// The rejected set is the POSIX-invalid one (Lini targets macOS first). Names that
/// are legal on APFS/HFS+ but problematic on other platforms — trailing dots/spaces,
/// all-dot names like `...`, control characters, and Windows-reserved names (`CON`,
/// `NUL`, …) — are intentionally NOT rejected here; cross-platform hardening is a
/// future concern. An OS-level rejection still surfaces as a propagated [`FsError`].
///
/// [`FsError`]: lini_fs::FsError
///
/// [`Workspace::create_file`]: lini_fs::Workspace::create_file
/// [`Workspace::create_dir`]: lini_fs::Workspace::create_dir
/// [`Workspace::rename`]: lini_fs::Workspace::rename
pub fn validate_name(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.trim().is_empty() {
        return Err(NameError::Whitespace);
    }
    if name.contains('/') || name.contains('\\') {
        return Err(NameError::Separator);
    }
    if name.contains('\0') {
        return Err(NameError::NulByte);
    }
    if name == "." || name == ".." {
        return Err(NameError::Reserved);
    }
    if name.len() > MAX_NAME_LEN {
        return Err(NameError::TooLong);
    }
    Ok(())
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn empty_name_rejected() {
        assert_eq!(validate_name(""), Err(NameError::Empty));
    }

    #[test]
    fn whitespace_only_rejected() {
        assert_eq!(validate_name("   "), Err(NameError::Whitespace));
        assert_eq!(validate_name("\t"), Err(NameError::Whitespace));
    }

    #[test]
    fn separator_rejected() {
        assert_eq!(validate_name("a/b"), Err(NameError::Separator));
        assert_eq!(validate_name("a\\b"), Err(NameError::Separator));
    }

    #[test]
    fn reserved_names_rejected() {
        assert_eq!(validate_name("."), Err(NameError::Reserved));
        assert_eq!(validate_name(".."), Err(NameError::Reserved));
    }

    #[test]
    fn nul_byte_rejected() {
        assert_eq!(validate_name("a\0b"), Err(NameError::NulByte));
    }

    #[test]
    fn too_long_rejected() {
        let long = "a".repeat(MAX_NAME_LEN + 1);
        assert_eq!(validate_name(&long), Err(NameError::TooLong));
    }

    #[test]
    fn valid_names_accepted() {
        assert_eq!(validate_name("main.rs"), Ok(()));
        assert_eq!(validate_name("sub dir"), Ok(()));
        assert_eq!(validate_name(".hidden"), Ok(()));
        assert_eq!(validate_name(&"a".repeat(MAX_NAME_LEN)), Ok(()));
    }
}
