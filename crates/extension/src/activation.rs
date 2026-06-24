//! Activation-event matching + lazy instantiation.
//!
//! An extension's *code* is instantiated on the first runtime trigger that matches one of its
//! declared [`ActivationEvent`]s. Data-only contributions (themes/keymaps/grammars) never appear
//! here. Activation is **lazy** (nothing runs until a match) and **once** (a second matching
//! trigger activates nothing new).
//!
//! Activation strings come from an attacker-controllable manifest ([`crate::Manifest`]'s raw
//! `activation_events`). Parsing **degrades** — an unknown prefix or malformed string is dropped
//! ([`ActivationEvent::parse`] returns `None`; [`ActivationEvent::parse_all`] skips it) — and
//! **never panics**. The wasmtime instantiation itself is *not* done here: this module is the
//! headless matching + hook seam; the host (workstream `S5`) instantiates the matched guest.

use std::collections::BTreeSet;

/// A declared activation event (one entry of `activationEvents[]` in the manifest).
///
/// Parsed from the raw strings in [`crate::Manifest`]'s `activation_events` via
/// [`ActivationEvent::parse`]. An unknown or malformed string degrades to `None` rather than
/// failing — activation strings are attacker-controllable, so parsing never panics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationEvent {
    /// Activate when a specific command id is invoked (`onCommand:<id>`).
    OnCommand(String),
    /// Activate when a document of this language becomes active (`onLanguage:<id>`).
    OnLanguage(String),
    /// Activate when a named view is shown (`onView:<id>`).
    OnView(String),
    /// Activate when the workspace contains a matching file/glob (`workspaceContains:<glob>`).
    WorkspaceContains(String),
    /// Activate unconditionally at startup (`onStartup` — use sparingly).
    OnStartup,
}

/// A runtime occurrence that may activate extensions.
///
/// The host raises a trigger (a command invoked, a language opened, a view shown, a workspace
/// path matched, or startup) and asks an [`ActivationSet`] which registered extensions it fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationTrigger {
    /// A command was invoked.
    Command(String),
    /// A document of this language became active.
    Language(String),
    /// A view was shown.
    View(String),
    /// A workspace path/glob was found present.
    WorkspacePath(String),
    /// The host started.
    Startup,
}

impl ActivationEvent {
    /// Parse one manifest activation string, returning `None` for an unknown or malformed kind.
    ///
    /// `"onCommand:<id>"` → [`OnCommand`](Self::OnCommand), `"onLanguage:<id>"` →
    /// [`OnLanguage`](Self::OnLanguage), `"onView:<id>"` → [`OnView`](Self::OnView),
    /// `"workspaceContains:<glob>"` → [`WorkspaceContains`](Self::WorkspaceContains), and the bare
    /// `"onStartup"` → [`OnStartup`](Self::OnStartup). Anything else (an unknown prefix, no `:`
    /// separator, junk) **degrades to `None`** — it is ignored, never a panic.
    pub fn parse(s: &str) -> Option<ActivationEvent> {
        if s == "onStartup" {
            return Some(ActivationEvent::OnStartup);
        }
        let (kind, value) = s.split_once(':')?;
        let value = value.to_string();
        match kind {
            "onCommand" => Some(ActivationEvent::OnCommand(value)),
            "onLanguage" => Some(ActivationEvent::OnLanguage(value)),
            "onView" => Some(ActivationEvent::OnView(value)),
            "workspaceContains" => Some(ActivationEvent::WorkspaceContains(value)),
            _ => None,
        }
    }

    /// Parse every raw activation string, **silently dropping** the ones that fail to parse.
    ///
    /// This is the seam from [`crate::Manifest`]'s raw `activation_events` to the typed model: an
    /// attacker-supplied manifest with a few junk entries still yields the valid events, with the
    /// unknown ones degraded away (see [`parse`](Self::parse)).
    pub fn parse_all<S: AsRef<str>>(raw: &[S]) -> Vec<ActivationEvent> {
        raw.iter()
            .filter_map(|s| ActivationEvent::parse(s.as_ref()))
            .collect()
    }

    /// Whether this declared event is satisfied by a runtime `trigger`.
    ///
    /// An event fires only for the *same kind* with an *equal value*: an
    /// [`OnCommand`](Self::OnCommand) never matches a [`Language`](ActivationTrigger::Language)
    /// trigger, and `onCommand:a` never matches the command `b`.
    pub fn matches(&self, trigger: &ActivationTrigger) -> bool {
        match (self, trigger) {
            (ActivationEvent::OnCommand(a), ActivationTrigger::Command(b)) => a == b,
            (ActivationEvent::OnLanguage(a), ActivationTrigger::Language(b)) => a == b,
            (ActivationEvent::OnView(a), ActivationTrigger::View(b)) => a == b,
            (ActivationEvent::WorkspaceContains(a), ActivationTrigger::WorkspacePath(b)) => a == b,
            (ActivationEvent::OnStartup, ActivationTrigger::Startup) => true,
            _ => false,
        }
    }
}

/// Resolves which extensions a runtime trigger activates, tracking lazy once-only activation.
///
/// At ingest the host [`register`](Self::register)s each code-bearing extension's declared events.
/// At runtime it asks [`pending_for`](Self::pending_for) / [`activate`](Self::activate) which
/// extensions a trigger fires. **The set holds no guest code and instantiates nothing** — it is the
/// headless matching + hook seam; on activation it returns the ids the host instantiates (the
/// wasmtime component instantiation lives in a later workstream task, not here). Data-only
/// contributions (themes/keymaps/grammars) are simply never registered, so they never appear.
#[derive(Debug, Default)]
pub struct ActivationSet {
    /// `(extension id, declared events)` for every code-bearing extension.
    registered: Vec<(String, Vec<ActivationEvent>)>,
    /// Extensions already instantiated (so they never fire twice).
    active: BTreeSet<String>,
}

impl ActivationSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an extension's declared activation events (call once at ingest).
    ///
    /// Registering the same id twice records both entries; either can fire it (the once-only
    /// guard in [`activate`](Self::activate) still ensures it instantiates at most once).
    pub fn register(&mut self, ext_id: &str, events: &[ActivationEvent]) {
        self.registered.push((ext_id.to_string(), events.to_vec()));
    }

    /// The extensions whose declared events match `trigger` and are **not yet active**.
    ///
    /// Pure: it inspects state without mutating it, so the host can preview a trigger. Ids are
    /// returned in registration order; an already-active extension is omitted.
    pub fn pending_for(&self, trigger: &ActivationTrigger) -> Vec<String> {
        let mut seen = BTreeSet::new();
        self.registered
            .iter()
            .filter(|(id, events)| {
                !self.active.contains(id) && events.iter().any(|e| e.matches(trigger))
            })
            .filter(|(id, _)| seen.insert(id.clone()))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Fire `trigger`: mark every pending match active and return the **newly-activated** ids.
    ///
    /// This is the lazy-instantiation hook — the host instantiates each returned id's guest code
    /// exactly once. Idempotent: a repeated trigger (or one matching an already-active extension)
    /// returns an empty vec, so nothing is instantiated twice.
    pub fn activate(&mut self, trigger: &ActivationTrigger) -> Vec<String> {
        let newly = self.pending_for(trigger);
        for id in &newly {
            self.active.insert(id.clone());
        }
        newly
    }

    /// Whether an extension has already been activated (instantiated).
    pub fn is_active(&self, ext_id: &str) -> bool {
        self.active.contains(ext_id)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn parses_each_event_kind() {
        assert_eq!(
            ActivationEvent::parse("onCommand:x.go"),
            Some(ActivationEvent::OnCommand("x.go".into()))
        );
        assert_eq!(
            ActivationEvent::parse("onLanguage:markdown"),
            Some(ActivationEvent::OnLanguage("markdown".into()))
        );
        assert_eq!(
            ActivationEvent::parse("onView:explorer"),
            Some(ActivationEvent::OnView("explorer".into()))
        );
        assert_eq!(
            ActivationEvent::parse("workspaceContains:Cargo.toml"),
            Some(ActivationEvent::WorkspaceContains("Cargo.toml".into()))
        );
        assert_eq!(
            ActivationEvent::parse("onStartup"),
            Some(ActivationEvent::OnStartup)
        );
    }

    #[test]
    fn unknown_or_malformed_event_degrades_to_none() {
        // Unknown prefix.
        assert_eq!(ActivationEvent::parse("onMystery:z"), None);
        assert_eq!(ActivationEvent::parse("onBogus:x"), None);
        // No `:` separator and not the bare `onStartup` form.
        assert_eq!(ActivationEvent::parse("garbage"), None);
        // Empty / whitespace.
        assert_eq!(ActivationEvent::parse(""), None);
        // Known prefix with empty value still parses (the *value* may be empty).
        assert_eq!(
            ActivationEvent::parse("onCommand:"),
            Some(ActivationEvent::OnCommand(String::new()))
        );
    }

    #[test]
    fn parse_all_drops_unknowns_and_keeps_the_rest() {
        let raw = vec![
            "onLanguage:rust".to_string(),
            "onBogus:nope".to_string(), // dropped
            "onCommand:lini.format".to_string(),
            "garbage".to_string(), // dropped
        ];
        assert_eq!(
            ActivationEvent::parse_all(&raw),
            vec![
                ActivationEvent::OnLanguage("rust".into()),
                ActivationEvent::OnCommand("lini.format".into()),
            ]
        );
    }

    #[test]
    fn trigger_matches_only_the_same_kind_and_value() {
        let ev = ActivationEvent::OnLanguage("markdown".into());
        assert!(ev.matches(&ActivationTrigger::Language("markdown".into())));
        // Same kind, different value.
        assert!(!ev.matches(&ActivationTrigger::Language("rust".into())));
        // Different kind, same value string.
        assert!(!ev.matches(&ActivationTrigger::Command("markdown".into())));
    }

    #[test]
    fn command_trigger_fires_matching_event_not_a_different_one() {
        let go = ActivationEvent::OnCommand("x.go".into());
        let stop = ActivationEvent::OnCommand("x.stop".into());
        assert!(go.matches(&ActivationTrigger::Command("x.go".into())));
        assert!(!stop.matches(&ActivationTrigger::Command("x.go".into())));
    }

    #[test]
    fn workspace_contains_matches_an_exact_path() {
        let ev = ActivationEvent::WorkspaceContains("Cargo.toml".into());
        assert!(ev.matches(&ActivationTrigger::WorkspacePath("Cargo.toml".into())));
        assert!(!ev.matches(&ActivationTrigger::WorkspacePath("package.json".into())));
    }

    #[test]
    fn startup_event_fires_only_on_startup_trigger() {
        let ev = ActivationEvent::OnStartup;
        assert!(ev.matches(&ActivationTrigger::Startup));
        assert!(!ev.matches(&ActivationTrigger::Command("x".into())));
    }

    #[test]
    fn activation_set_resolves_extensions_for_a_trigger() {
        let mut set = ActivationSet::new();
        set.register(
            "word-count",
            &[ActivationEvent::OnLanguage("markdown".into())],
        );
        set.register("rust-tools", &[ActivationEvent::OnLanguage("rust".into())]);
        // Independent oracle: only word-count declares onLanguage:markdown.
        assert_eq!(
            set.pending_for(&ActivationTrigger::Language("markdown".into())),
            vec!["word-count".to_string()]
        );
        assert_eq!(
            set.pending_for(&ActivationTrigger::Language("rust".into())),
            vec!["rust-tools".to_string()]
        );
        assert!(set
            .pending_for(&ActivationTrigger::Language("go".into()))
            .is_empty());
    }

    #[test]
    fn activation_is_lazy_and_fires_once() {
        let mut set = ActivationSet::new();
        set.register(
            "word-count",
            &[ActivationEvent::OnLanguage("markdown".into())],
        );
        // Nothing is active until a trigger arrives (lazy).
        assert!(!set.is_active("word-count"));
        // First markdown trigger activates word-count; it is then no longer pending.
        assert_eq!(
            set.activate(&ActivationTrigger::Language("markdown".into())),
            vec!["word-count".to_string()]
        );
        assert!(set.is_active("word-count"));
        assert!(set
            .pending_for(&ActivationTrigger::Language("markdown".into()))
            .is_empty());
        // A second identical trigger activates nothing new (already active).
        assert!(set
            .activate(&ActivationTrigger::Language("markdown".into()))
            .is_empty());
    }

    #[test]
    fn an_extension_with_multiple_events_activates_on_any_of_them() {
        let mut set = ActivationSet::new();
        set.register(
            "multi",
            &[
                ActivationEvent::OnCommand("multi.run".into()),
                ActivationEvent::OnLanguage("toml".into()),
            ],
        );
        // The language trigger activates it...
        assert_eq!(
            set.activate(&ActivationTrigger::Language("toml".into())),
            vec!["multi".to_string()]
        );
        // ...and the command trigger no longer re-activates it (already active).
        assert!(set
            .activate(&ActivationTrigger::Command("multi.run".into()))
            .is_empty());
    }

    #[test]
    fn a_duplicately_registered_extension_is_listed_once_per_trigger() {
        // Two registrations of the same id, both matching the same trigger, must not yield
        // duplicate ids (the host would otherwise try to instantiate it twice).
        let mut set = ActivationSet::new();
        set.register("dup", &[ActivationEvent::OnLanguage("rust".into())]);
        set.register("dup", &[ActivationEvent::OnCommand("dup.run".into())]);
        // A rust trigger matches only the first registration; pending lists `dup` once.
        assert_eq!(
            set.pending_for(&ActivationTrigger::Language("rust".into())),
            vec!["dup".to_string()]
        );
        // Now register a third entry that ALSO matches the same trigger.
        set.register("dup", &[ActivationEvent::OnLanguage("rust".into())]);
        assert_eq!(
            set.pending_for(&ActivationTrigger::Language("rust".into())),
            vec!["dup".to_string()]
        );
        // Activating once marks it active; the command registration no longer fires it.
        assert_eq!(
            set.activate(&ActivationTrigger::Language("rust".into())),
            vec!["dup".to_string()]
        );
        assert!(set
            .activate(&ActivationTrigger::Command("dup.run".into()))
            .is_empty());
    }

    #[test]
    fn parse_all_of_empty_input_is_empty() {
        let raw: Vec<String> = Vec::new();
        assert!(ActivationEvent::parse_all(&raw).is_empty());
    }

    #[test]
    fn parse_all_grounds_in_a_real_manifest() {
        // The seam from `Manifest`'s raw `activation_events` (attacker-controllable) to the typed
        // model: junk degrades away, the rest parse.
        let src = r#"{
            "id": "demo",
            "version": "0.1.0",
            "activationEvents": ["onLanguage:markdown", "onBogus:x", "onCommand:demo.go"]
        }"#;
        let (manifest, _warnings) = crate::Manifest::parse(src).unwrap();
        assert_eq!(
            ActivationEvent::parse_all(&manifest.activation_events),
            vec![
                ActivationEvent::OnLanguage("markdown".into()),
                ActivationEvent::OnCommand("demo.go".into()),
            ]
        );
    }
}
