//! The default-deny capability model. A [`GrantSet`] is derived from the manifest; an ungranted
//! host call is denied with [`CapabilityDenied`]. `net` + process grants are *typed and surfaced*
//! but not fully enforced in v1 (no example needs them — documented, not silent).
//!
//! Capability strings come from an attacker-controllable manifest ([`crate::Manifest`]'s raw
//! `capabilities`). Parsing **degrades** — an unknown string is dropped ([`Capability::parse`]
//! returns `None`; [`Capability::parse_all`] skips it) — and **never panics**. The grant check is
//! **default-deny**: an empty [`GrantSet`] permits nothing, and `editor:read` never implies
//! `editor:write` (the reverse subsumption is intentional — see [`GrantSet::check`]).

use crate::error::CapabilityDenied;

/// A capability an extension may request and the host may grant.
///
/// Parsed from the raw strings in [`crate::Manifest`]'s `capabilities` via [`Capability::parse`]
/// (an unknown string degrades to `None`, never a panic). The `net`/process variants are *typed and
/// surfaced* so a manifest declaring them is recorded faithfully, but they are not wired into a live
/// host import in v1 (no shipped example needs them — documented, not silently dropped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capability {
    /// Execute a registered command (`exec-command`).
    CommandsExec,
    /// Read buffer text/selection (`read-text`, `read-selection`).
    EditorRead,
    /// Apply edits / decorations (`apply-edit`, `add-decoration`).
    EditorWrite,
    /// Read files matching a glob (`read-file`).
    FsRead(String),
    /// Write files (typed + surfaced; not wired in v1 — the example is *denied* this).
    FsWrite,
    /// Network egress to an origin allowlist (typed + surfaced; not wired in v1).
    Net(Vec<String>),
    /// Spawn a subprocess (typed + surfaced; not wired in v1).
    ProcessExec,
}

impl Capability {
    /// Parse one manifest capability string, returning `None` for an unknown form.
    ///
    /// `"commands"` → [`CommandsExec`](Self::CommandsExec), `"editor:read"` →
    /// [`EditorRead`](Self::EditorRead), `"editor:write"` → [`EditorWrite`](Self::EditorWrite),
    /// `"fs:read:<glob>"` → [`FsRead`](Self::FsRead), `"fs:write"` → [`FsWrite`](Self::FsWrite),
    /// `"net:<origin>"` → [`Net`](Self::Net), `"process"` → [`ProcessExec`](Self::ProcessExec).
    /// Anything else (an unknown label, junk) **degrades to `None`** — it is ignored, never a panic.
    pub fn parse(s: &str) -> Option<Capability> {
        match s {
            "commands" => Some(Capability::CommandsExec),
            "editor:read" => Some(Capability::EditorRead),
            "editor:write" => Some(Capability::EditorWrite),
            "fs:write" => Some(Capability::FsWrite),
            "process" => Some(Capability::ProcessExec),
            other => {
                if let Some(glob) = other.strip_prefix("fs:read:") {
                    Some(Capability::FsRead(glob.to_string()))
                } else {
                    other
                        .strip_prefix("net:")
                        .map(|origin| Capability::Net(vec![origin.to_string()]))
                }
            }
        }
    }

    /// Parse every raw capability string, **silently dropping** the ones that fail to parse.
    ///
    /// This is the seam from [`crate::Manifest`]'s raw `capabilities` (attacker-controllable) to the
    /// typed model: a manifest with a few junk entries still yields the valid capabilities, the
    /// unknown ones degraded away (see [`parse`](Self::parse)). Kept pure and silent — surfacing a
    /// warning for an unknown capability is a host-layer concern, mirroring
    /// [`crate::ActivationEvent::parse_all`].
    pub fn parse_all<S: AsRef<str>>(raw: &[S]) -> Vec<Capability> {
        raw.iter()
            .filter_map(|s| Capability::parse(s.as_ref()))
            .collect()
    }

    /// The human-readable label used in [`CapabilityDenied`] messages.
    pub fn label(&self) -> String {
        match self {
            Capability::CommandsExec => "commands".into(),
            Capability::EditorRead => "editor:read".into(),
            Capability::EditorWrite => "editor:write".into(),
            Capability::FsRead(g) => format!("fs:read:{g}"),
            Capability::FsWrite => "fs:write".into(),
            Capability::Net(o) => format!("net:{}", o.join(",")),
            Capability::ProcessExec => "process".into(),
        }
    }
}

/// The default-deny set of granted capabilities for one extension instance.
///
/// Derived from a manifest's requested capabilities via [`GrantSet::from_manifest`]. The empty set
/// ([`GrantSet::default`]) permits nothing; every capability-bearing host import asks
/// [`check`](Self::check) (or [`check_fs_read`](Self::check_fs_read) for path-scoped reads) whether
/// its capability was granted, and an ungranted call is refused with [`CapabilityDenied`].
#[derive(Debug, Clone, Default)]
pub struct GrantSet {
    /// The extension id, retained for host/registry diagnostics (the denial value itself names the
    /// import + capability, not the extension, so this keeps the identity available).
    ext_id: String,
    /// The capabilities the manifest requested (and the host granted) for this instance.
    granted: Vec<Capability>,
}

impl GrantSet {
    /// Derive a grant set from a manifest's requested capabilities.
    pub fn from_manifest(ext_id: &str, requested: &[Capability]) -> Self {
        Self {
            ext_id: ext_id.to_string(),
            granted: requested.to_vec(),
        }
    }

    /// The extension id this grant set belongs to (for host/registry diagnostics).
    pub fn extension_id(&self) -> &str {
        &self.ext_id
    }

    /// Check a (non-`fs:read`) capability against the `import` requesting it.
    ///
    /// `Ok` if granted, else a [`CapabilityDenied`] naming the refused `import` (the WIT host import,
    /// e.g. `"apply-edit"`) and the capability the manifest would have needed (`cap.label()`).
    /// Subsumption is asymmetric: `editor:write` covers an `editor:read` use, but `editor:read`
    /// never covers `editor:write` (default-deny). `fs:read` is path-checked separately
    /// (see [`check_fs_read`](Self::check_fs_read)).
    pub fn check(&self, import: &str, cap: &Capability) -> Result<(), CapabilityDenied> {
        let granted = self.granted.iter().any(|g| g == cap)
            // editor:write subsumes the read use; the reverse never holds.
            || matches!(cap, Capability::EditorRead)
                && self.granted.contains(&Capability::EditorWrite);
        if granted {
            Ok(())
        } else {
            Err(self.deny(import, cap.label()))
        }
    }

    /// Check that *some* granted `fs:read` glob covers `path`, against the `import` requesting it.
    ///
    /// `Ok` if a granted glob matches; else a [`CapabilityDenied`] naming the refused `import`
    /// (e.g. `"read-file"`) and the path-scoped capability label `fs:read:<path>`.
    ///
    /// `path` is assumed to be host-canonicalized and traversal-free (no `..` components): this is a
    /// suffix/shape matcher, not a path-safety boundary. The host MUST canonicalize and reject
    /// traversal before calling — never pass a raw guest-supplied path here.
    pub fn check_fs_read(&self, import: &str, path: &str) -> Result<(), CapabilityDenied> {
        let ok = self
            .granted
            .iter()
            .any(|g| matches!(g, Capability::FsRead(glob) if glob_matches(glob, path)));
        if ok {
            Ok(())
        } else {
            Err(self.deny(import, format!("fs:read:{path}")))
        }
    }

    /// Whether `cap` is granted — a membership check ignoring the requesting import.
    ///
    /// True iff [`check`](Self::check) succeeds (so `editor:write` subsumes an `editor:read` query,
    /// and the empty set permits nothing). For path-scoped `fs:read` use
    /// [`check_fs_read`](Self::check_fs_read) instead — this check ignores the glob/path dimension.
    pub fn allows(&self, cap: &Capability) -> bool {
        self.check("", cap).is_ok()
    }

    /// Whether any granted glob is a broad wildcard (`**` / `*`), flagged for install-time review.
    pub fn has_wildcard(&self) -> bool {
        self.granted
            .iter()
            .any(|g| matches!(g, Capability::FsRead(glob) if glob == "**" || glob == "*"))
    }

    /// Build a [`CapabilityDenied`] naming the refused host `import` and the needed `capability`.
    /// The extension identity is not carried in the denial value — the host reads it via
    /// [`extension_id`](Self::extension_id) when logging.
    fn deny(&self, import: &str, capability: String) -> CapabilityDenied {
        CapabilityDenied {
            import: import.to_string(),
            capability,
        }
    }
}

/// A minimal glob matcher for `fs:read` grants: supports a trailing `**` and a `*.ext` suffix —
/// enough for v1's path checks. (A full glob engine is deferred; this is intentionally narrow.)
fn glob_matches(glob: &str, path: &str) -> bool {
    if glob == "**" || glob == "*" {
        return true;
    }
    if let Some(rest) = glob.strip_prefix("**/") {
        return glob_matches(rest, path)
            || path
                .rsplit_once('/')
                .is_some_and(|(_, base)| glob_matches(rest, base));
    }
    if let Some(ext) = glob.strip_prefix("*.") {
        return path.rsplit_once('.').is_some_and(|(_, e)| e == ext);
    }
    glob == path
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn parses_capability_string_forms() {
        assert_eq!(
            Capability::parse("commands"),
            Some(Capability::CommandsExec)
        );
        assert_eq!(
            Capability::parse("editor:read"),
            Some(Capability::EditorRead)
        );
        assert_eq!(
            Capability::parse("editor:write"),
            Some(Capability::EditorWrite)
        );
        assert_eq!(
            Capability::parse("fs:read:**/*.md"),
            Some(Capability::FsRead("**/*.md".into()))
        );
        assert_eq!(Capability::parse("fs:write"), Some(Capability::FsWrite));
        assert_eq!(
            Capability::parse("net:https://example.com"),
            Some(Capability::Net(vec!["https://example.com".into()]))
        );
        assert_eq!(Capability::parse("process"), Some(Capability::ProcessExec));
        assert_eq!(Capability::parse("telepathy"), None);
    }

    #[test]
    fn grant_set_is_default_deny() {
        let empty = GrantSet::default();
        assert!(
            empty.check("read-text", &Capability::EditorRead).is_err(),
            "default-deny: nothing granted"
        );
    }

    #[test]
    fn grant_set_from_manifest_permits_only_declared() {
        let grants = GrantSet::from_manifest("word-count", &[Capability::EditorRead]);
        assert!(grants.check("read-text", &Capability::EditorRead).is_ok());
        let denied = grants
            .check("apply-edit", &Capability::FsWrite)
            .unwrap_err();
        assert_eq!(denied.import, "apply-edit");
        assert!(denied.capability.contains("fs:write"));
    }

    #[test]
    fn extension_id_is_retained_for_diagnostics() {
        let grants = GrantSet::from_manifest("word-count", &[Capability::EditorRead]);
        assert_eq!(grants.extension_id(), "word-count");
    }

    #[test]
    fn allows_is_membership_with_subsumption_and_default_deny() {
        let grants = GrantSet::from_manifest("word-count", &[Capability::EditorRead]);
        // Granted → true.
        assert!(grants.allows(&Capability::EditorRead));
        // Ungranted → false.
        assert!(!grants.allows(&Capability::FsWrite));
        // Default-deny: the empty set permits nothing.
        assert!(!GrantSet::default().allows(&Capability::EditorRead));
        // editor:write subsumes the editor:read query (asymmetric, like `check`).
        let writer = GrantSet::from_manifest("x", &[Capability::EditorWrite]);
        assert!(writer.allows(&Capability::EditorRead));
        assert!(writer.allows(&Capability::EditorWrite));
        // ...but read alone never grants write.
        assert!(!grants.allows(&Capability::EditorWrite));
    }

    #[test]
    fn editor_write_subsumes_editor_read() {
        // Granting write implies the read use (apply-edit needs to read first); the reverse never
        // holds (read does not grant write — default-deny is asymmetric).
        let grants = GrantSet::from_manifest("x", &[Capability::EditorWrite]);
        assert!(grants.check("read-text", &Capability::EditorRead).is_ok());
        let denied = grants
            .check("read-text", &Capability::EditorRead)
            .and(grants.check("apply-edit", &Capability::EditorWrite));
        assert!(denied.is_ok(), "write is granted, read is subsumed");
        // The reverse: read alone does NOT grant write.
        let read_only = GrantSet::from_manifest("x", &[Capability::EditorRead]);
        assert!(read_only
            .check("apply-edit", &Capability::EditorWrite)
            .is_err());
    }

    #[test]
    fn fs_read_glob_must_cover_the_requested_path() {
        let grants = GrantSet::from_manifest("x", &[Capability::FsRead("**/*.md".into())]);
        assert!(grants.check_fs_read("read-file", "notes/a.md").is_ok());
        let denied = grants.check_fs_read("read-file", "src/a.rs").unwrap_err();
        assert_eq!(denied.import, "read-file");
        assert!(denied.capability.contains("fs:read:src/a.rs"));
    }

    #[test]
    fn fs_read_is_default_deny_with_no_grant() {
        let empty = GrantSet::default();
        assert!(empty.check_fs_read("read-file", "a.md").is_err());
    }

    #[test]
    fn wildcard_grant_is_flagged() {
        let grants = GrantSet::from_manifest("x", &[Capability::FsRead("**".into())]);
        assert!(
            grants.has_wildcard(),
            "a `**` fs grant is flagged for install-time review"
        );
        // A single `*` is likewise broad.
        let star = GrantSet::from_manifest("x", &[Capability::FsRead("*".into())]);
        assert!(star.has_wildcard());
        // A scoped glob is not a wildcard.
        let scoped = GrantSet::from_manifest("x", &[Capability::FsRead("**/*.md".into())]);
        assert!(!scoped.has_wildcard());
    }

    #[test]
    fn label_round_trips_every_variant() {
        assert_eq!(Capability::CommandsExec.label(), "commands");
        assert_eq!(Capability::EditorRead.label(), "editor:read");
        assert_eq!(Capability::EditorWrite.label(), "editor:write");
        assert_eq!(Capability::FsRead("a/b".into()).label(), "fs:read:a/b");
        assert_eq!(Capability::FsWrite.label(), "fs:write");
        assert_eq!(
            Capability::Net(vec!["a".into(), "b".into()]).label(),
            "net:a,b"
        );
        assert_eq!(Capability::ProcessExec.label(), "process");
    }

    #[test]
    fn glob_matches_covers_each_arm() {
        // Wildcard arms.
        assert!(glob_matches("**", "anything/at/all"));
        assert!(glob_matches("*", "x"));
        // `**/` recursion: matches the rest at the root or in any subdirectory.
        assert!(glob_matches("**/*.md", "a.md"));
        assert!(glob_matches("**/*.md", "deep/nested/a.md"));
        assert!(!glob_matches("**/*.md", "a.rs"));
        // Bare extension suffix.
        assert!(glob_matches("*.toml", "Cargo.toml"));
        assert!(!glob_matches("*.toml", "Cargo.lock"));
        // A path with no extension never matches an extension glob.
        assert!(!glob_matches("*.toml", "Makefile"));
        // Exact literal match.
        assert!(glob_matches("Cargo.toml", "Cargo.toml"));
        assert!(!glob_matches("Cargo.toml", "other.toml"));
    }

    #[test]
    fn parse_all_drops_unknowns_and_grounds_in_a_real_manifest() {
        // The seam from `Manifest`'s raw `capabilities` (attacker-controllable) to the typed model:
        // junk degrades away, the rest parse.
        let src = r#"{
            "id": "demo",
            "version": "0.1.0",
            "capabilities": ["editor:read", "telepathy", "fs:read:**/*.md"]
        }"#;
        let (manifest, _warnings) = crate::Manifest::parse(src).unwrap();
        assert_eq!(
            Capability::parse_all(&manifest.capabilities),
            vec![Capability::EditorRead, Capability::FsRead("**/*.md".into()),]
        );
    }

    #[test]
    fn parse_all_of_empty_input_is_empty() {
        let raw: Vec<String> = Vec::new();
        assert!(Capability::parse_all(&raw).is_empty());
    }
}
