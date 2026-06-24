//! The contribution registry: ingests manifests, dedups colliding ids by precedence tier, and
//! exposes typed queries the Phase-5 `CommandRegistry`/`ThemeSet`/`Keymap` are populated from.
//!
//! Ingests parsed manifests (built-in and future third-party) into a deduplicated, precedence-
//! ordered index of contributions (commands, keybindings, themes, languages, settings, status-bar
//! items). A duplicate id within one precedence tier is a [`RegistryError`]; across tiers the higher
//! tier wins (the lower ingest is a silent no-op). Each kind is keyed by id in a `BTreeMap` (for
//! O(log n) dedup), but every slot also records a monotonic insertion sequence so the typed queries
//! return contributions in **registration order** — the order they were first ingested, not id-sorted
//! — matching the Phase-5 `CommandRegistry`'s "predictable palette order" contract. An across-tier
//! override of an existing key replaces the value but keeps the key's original sequence (it stays in
//! its palette slot); it does not jump to the end.

use std::collections::BTreeMap;

use crate::error::RegistryError;
use crate::manifest::{
    CommandContribution, Contributions, KeybindingContribution, LanguageContribution, Manifest,
    SettingsContribution, StatusBarItemContribution, ThemeContribution,
};

/// The precedence tier of a contribution (§7.4 — names, not numeric weights). Higher tiers win
/// over lower; a same-tier id collision is an error.
///
/// The derived `PartialOrd`/`Ord` gives the intended ordering `Fallback < Default < Extend <
/// Override` (the variants are declared weakest-to-strongest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrecedenceTier {
    /// The weakest tier — used only if nothing else provides the id.
    Fallback,
    /// The normal built-in/extension tier.
    Default,
    /// Augments a `default` contribution.
    Extend,
    /// The strongest tier — always wins.
    Override,
}

impl PrecedenceTier {
    /// A stable name for diagnostics (used in [`RegistryError::DuplicateAtTier`]).
    pub fn name(self) -> &'static str {
        match self {
            PrecedenceTier::Fallback => "fallback",
            PrecedenceTier::Default => "default",
            PrecedenceTier::Extend => "extend",
            PrecedenceTier::Override => "override",
        }
    }
}

/// One tier-tagged contribution slot keyed by id, recording the source extension for diagnostics.
///
/// `seq` is the monotonic insertion sequence assigned when the key is **first** ingested; a later
/// across-tier override of the same key replaces `value`/`tier`/`source_ext` but keeps the original
/// `seq`, so the contribution stays in its registration-order palette slot. The typed queries sort by
/// `seq` to restore registration order from the id-keyed `BTreeMap`.
#[derive(Debug, Clone)]
struct Slot<T> {
    tier: PrecedenceTier,
    source_ext: String,
    seq: u64,
    value: T,
}

/// Insert/replace by precedence: a strictly-higher tier wins, a strictly-lower tier is ignored, a
/// same-tier id collision is a [`RegistryError::DuplicateAtTier`].
///
/// On a first insert the key takes the next sequence from `next_seq` (advancing it); on an across-tier
/// override the key **keeps** its original sequence (it stays in its registration slot) — only
/// `value`/`tier`/`source_ext` change. This preserves both the exact dedup/precedence semantics and
/// registration order.
fn merge<T>(
    map: &mut BTreeMap<String, Slot<T>>,
    next_seq: &mut u64,
    id: String,
    tier: PrecedenceTier,
    source_ext: &str,
    value: T,
) -> Result<(), RegistryError> {
    match map.get(&id) {
        Some(existing) if existing.tier == tier => Err(RegistryError::DuplicateAtTier {
            id,
            tier: tier.name(),
            a: existing.source_ext.clone(),
            b: source_ext.to_string(),
        }),
        Some(existing) if existing.tier > tier => Ok(()), // keep the higher tier
        Some(existing) => {
            // Across-tier override: a strictly-higher tier replaces the value but keeps the original
            // sequence, so it stays in its registration-order slot rather than jumping to the end.
            let seq = existing.seq;
            map.insert(
                id,
                Slot {
                    tier,
                    source_ext: source_ext.to_string(),
                    seq,
                    value,
                },
            );
            Ok(())
        }
        None => {
            let seq = *next_seq;
            *next_seq += 1;
            map.insert(
                id,
                Slot {
                    tier,
                    source_ext: source_ext.to_string(),
                    seq,
                    value,
                },
            );
            Ok(())
        }
    }
}

/// Collect a kind's slots into registration (insertion-sequence) order.
fn in_registration_order<T>(map: &BTreeMap<String, Slot<T>>) -> Vec<&T> {
    let mut slots: Vec<&Slot<T>> = map.values().collect();
    slots.sort_by_key(|s| s.seq);
    slots.into_iter().map(|s| &s.value).collect()
}

/// The aggregate contribution registry.
///
/// Built incrementally via [`Registry::ingest`] / [`Registry::ingest_contributions`]; the typed
/// `commands()`/`keybindings()`/… queries return the winning contributions in **registration order**
/// (the order they were first ingested), deterministically.
#[derive(Debug, Default)]
pub struct Registry {
    commands: BTreeMap<String, Slot<CommandContribution>>,
    keybindings: BTreeMap<String, Slot<KeybindingContribution>>,
    themes: BTreeMap<String, Slot<ThemeContribution>>,
    languages: BTreeMap<String, Slot<LanguageContribution>>,
    settings: BTreeMap<String, Slot<SettingsContribution>>,
    status_bar_items: BTreeMap<String, Slot<StatusBarItemContribution>>,
    /// The monotonic counter handed out as each new key's insertion sequence (shared across all
    /// kinds so query order within a kind matches the order its entries were first ingested).
    next_seq: u64,
}

impl Registry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ingest one manifest's contributions at `tier`. A same-tier id collision is an error; across
    /// tiers the higher tier wins (a lower-tier ingest of an already-claimed id is a silent no-op).
    ///
    /// Delegates to [`ingest_contributions`](Self::ingest_contributions) keyed on the manifest's id.
    pub fn ingest(&mut self, m: &Manifest, tier: PrecedenceTier) -> Result<(), RegistryError> {
        self.ingest_contributions(&m.id, &m.contributes, tier)
    }

    /// Ingest a [`Contributions`] block under the source id `id` at `tier`.
    ///
    /// This is the seam the built-ins use directly (they are a [`Contributions`], not a parsed
    /// [`Manifest`]). Same dedup/precedence semantics as [`ingest`](Self::ingest): a same-tier key
    /// collision is a [`RegistryError::DuplicateAtTier`]; across tiers the higher tier wins (a
    /// lower-tier ingest of an already-claimed key is a silent no-op). A first insert claims the next
    /// registration sequence; an across-tier override keeps the key's original sequence.
    pub fn ingest_contributions(
        &mut self,
        id: &str,
        c: &Contributions,
        tier: PrecedenceTier,
    ) -> Result<(), RegistryError> {
        for cmd in &c.commands {
            merge(
                &mut self.commands,
                &mut self.next_seq,
                cmd.id.clone(),
                tier,
                id,
                cmd.clone(),
            )?;
        }
        for k in &c.keybindings {
            let key = format!("{}@{}", k.key, k.command);
            merge(
                &mut self.keybindings,
                &mut self.next_seq,
                key,
                tier,
                id,
                k.clone(),
            )?;
        }
        for t in &c.themes {
            merge(
                &mut self.themes,
                &mut self.next_seq,
                t.name.clone(),
                tier,
                id,
                t.clone(),
            )?;
        }
        for l in &c.languages {
            merge(
                &mut self.languages,
                &mut self.next_seq,
                l.id.clone(),
                tier,
                id,
                l.clone(),
            )?;
        }
        for s in &c.settings {
            merge(
                &mut self.settings,
                &mut self.next_seq,
                s.key.clone(),
                tier,
                id,
                s.clone(),
            )?;
        }
        for s in &c.status_bar_items {
            merge(
                &mut self.status_bar_items,
                &mut self.next_seq,
                s.id.clone(),
                tier,
                id,
                s.clone(),
            )?;
        }
        Ok(())
    }

    /// All winning command contributions, in registration (first-ingest) order, deterministic.
    pub fn commands(&self) -> Vec<&CommandContribution> {
        in_registration_order(&self.commands)
    }
    /// All winning keybinding contributions, in registration (first-ingest) order, deterministic.
    pub fn keybindings(&self) -> Vec<&KeybindingContribution> {
        in_registration_order(&self.keybindings)
    }
    /// All winning theme contributions, in registration (first-ingest) order, deterministic.
    pub fn themes(&self) -> Vec<&ThemeContribution> {
        in_registration_order(&self.themes)
    }
    /// All winning language contributions, in registration (first-ingest) order, deterministic.
    pub fn languages(&self) -> Vec<&LanguageContribution> {
        in_registration_order(&self.languages)
    }
    /// All winning settings-schema contributions, in registration (first-ingest) order, deterministic.
    pub fn settings(&self) -> Vec<&SettingsContribution> {
        in_registration_order(&self.settings)
    }
    /// All winning status-bar item contributions, in registration (first-ingest) order, deterministic.
    pub fn status_bar_items(&self) -> Vec<&StatusBarItemContribution> {
        in_registration_order(&self.status_bar_items)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::manifest::Manifest;

    fn manifest_with_command(id: &str, cmd_id: &str, title: &str) -> Manifest {
        let src = format!(
            r#"{{"id":"{id}","version":"1.0.0","contributes":{{"commands":[{{"id":"{cmd_id}","title":"{title}"}}]}}}}"#
        );
        Manifest::parse(&src).unwrap().0
    }

    #[test]
    fn ingests_and_queries_typed_contributions() {
        let mut reg = Registry::new();
        reg.ingest(
            &manifest_with_command("a", "cmd.x", "X"),
            PrecedenceTier::Default,
        )
        .unwrap();
        let cmds = reg.commands();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].id, "cmd.x");
        assert_eq!(cmds[0].title, "X");
    }

    #[test]
    fn higher_tier_overrides_same_id() {
        let mut reg = Registry::new();
        reg.ingest(
            &manifest_with_command("builtin", "cmd.x", "Builtin X"),
            PrecedenceTier::Default,
        )
        .unwrap();
        reg.ingest(
            &manifest_with_command("plugin", "cmd.x", "Plugin X"),
            PrecedenceTier::Override,
        )
        .unwrap();
        let cmds = reg.commands();
        // Independent oracle: override beats default for the same id; exactly one entry remains.
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].title, "Plugin X");
    }

    #[test]
    fn lower_tier_does_not_override_higher() {
        let mut reg = Registry::new();
        reg.ingest(
            &manifest_with_command("plugin", "cmd.x", "Plugin X"),
            PrecedenceTier::Override,
        )
        .unwrap();
        reg.ingest(
            &manifest_with_command("builtin", "cmd.x", "Builtin X"),
            PrecedenceTier::Fallback,
        )
        .unwrap();
        assert_eq!(
            reg.commands()[0].title,
            "Plugin X",
            "fallback must not clobber override"
        );
    }

    #[test]
    fn same_tier_collision_is_an_error() {
        let mut reg = Registry::new();
        reg.ingest(
            &manifest_with_command("a", "cmd.x", "A"),
            PrecedenceTier::Default,
        )
        .unwrap();
        let err = reg
            .ingest(
                &manifest_with_command("b", "cmd.x", "B"),
                PrecedenceTier::Default,
            )
            .unwrap_err();
        assert!(matches!(err, RegistryError::DuplicateAtTier { ref id, .. } if id == "cmd.x"));
    }

    #[test]
    fn tiers_order_fallback_default_extend_override() {
        assert!(PrecedenceTier::Fallback < PrecedenceTier::Default);
        assert!(PrecedenceTier::Default < PrecedenceTier::Extend);
        assert!(PrecedenceTier::Extend < PrecedenceTier::Override);
    }

    // ---- coverage backfill ------------------------------------------------------------------

    /// `name()` maps every tier to its stable diagnostic string.
    #[test]
    fn tier_names_are_stable() {
        assert_eq!(PrecedenceTier::Fallback.name(), "fallback");
        assert_eq!(PrecedenceTier::Default.name(), "default");
        assert_eq!(PrecedenceTier::Extend.name(), "extend");
        assert_eq!(PrecedenceTier::Override.name(), "override");
    }

    /// A higher tier ingested SECOND still wins (the across-tier replace arm of `merge`).
    #[test]
    fn higher_tier_ingested_second_replaces_lower() {
        let mut reg = Registry::new();
        reg.ingest(
            &manifest_with_command("builtin", "cmd.x", "Builtin X"),
            PrecedenceTier::Fallback,
        )
        .unwrap();
        reg.ingest(
            &manifest_with_command("plugin", "cmd.x", "Plugin X"),
            PrecedenceTier::Override,
        )
        .unwrap();
        let cmds = reg.commands();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].title, "Plugin X");
    }

    /// An across-tier override keeps the key's ORIGINAL registration slot — it replaces the value in
    /// place rather than re-appending at the end. Two commands `a` then `b` are ingested at `Default`;
    /// overriding `a` at `Override` must leave the order `[a, b]` (a stayed first), with a's new title.
    #[test]
    fn override_keeps_original_registration_slot() {
        let src = r#"{
            "id": "base", "version": "1.0.0",
            "contributes": { "commands": [
              { "id": "a", "title": "A1" },
              { "id": "b", "title": "B1" } ] }
          }"#;
        let mut reg = Registry::new();
        reg.ingest(&Manifest::parse(src).unwrap().0, PrecedenceTier::Default)
            .unwrap();
        // Override `a` at a higher tier — it must replace in place, not move to the end.
        let over = r#"{
            "id": "over", "version": "1.0.0",
            "contributes": { "commands": [ { "id": "a", "title": "A2" } ] } }"#;
        reg.ingest(&Manifest::parse(over).unwrap().0, PrecedenceTier::Override)
            .unwrap();
        let cmds = reg.commands();
        assert_eq!(cmds.len(), 2);
        assert_eq!(
            cmds[0].id, "a",
            "overridden key keeps its first-ingest slot"
        );
        assert_eq!(cmds[0].title, "A2", "override replaced the value");
        assert_eq!(cmds[1].id, "b");
    }

    /// The collision error names both colliding source extensions and the tier.
    #[test]
    fn collision_error_names_sources_and_tier() {
        let mut reg = Registry::new();
        reg.ingest(
            &manifest_with_command("ext-a", "cmd.x", "A"),
            PrecedenceTier::Default,
        )
        .unwrap();
        let err = reg
            .ingest(
                &manifest_with_command("ext-b", "cmd.x", "B"),
                PrecedenceTier::Default,
            )
            .unwrap_err();
        let s = err.to_string();
        assert!(s.contains("cmd.x"), "{s}");
        assert!(s.contains("default"), "{s}");
        assert!(s.contains("ext-a"), "{s}");
        assert!(s.contains("ext-b"), "{s}");
    }

    /// Every contribution KIND round-trips through ingest into its typed, registration-order query.
    #[test]
    fn all_contribution_kinds_round_trip_in_registration_order() {
        let src = r#"{
            "id": "full", "version": "2.0.0",
            "contributes": {
              "commands":     [{ "id": "c.z", "title": "Z" }, { "id": "c.a", "title": "A" }],
              "keybindings":  [{ "key": "cmd-f", "command": "c.a" }],
              "themes":       [{ "name": "Night", "path": "themes/night.json" }],
              "languages":    [{ "id": "toml", "extensions": ["toml"] }],
              "settings":     [{ "key": "full.tabSize", "default": 4 }],
              "statusBarItems":[{ "id": "full.bar", "alignment": "left" }]
            }
          }"#;
        let m = Manifest::parse(src).unwrap().0;
        let mut reg = Registry::new();
        reg.ingest(&m, PrecedenceTier::Default).unwrap();

        // Commands come back in REGISTRATION order (as ingested): c.z before c.a — NOT id-sorted.
        let cmds = reg.commands();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].id, "c.z");
        assert_eq!(cmds[1].id, "c.a");

        let kbs = reg.keybindings();
        assert_eq!(kbs.len(), 1);
        assert_eq!(kbs[0].key, "cmd-f");
        assert_eq!(kbs[0].command, "c.a");

        let themes = reg.themes();
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].name, "Night");

        let langs = reg.languages();
        assert_eq!(langs.len(), 1);
        assert_eq!(langs[0].id, "toml");

        let settings = reg.settings();
        assert_eq!(settings.len(), 1);
        assert_eq!(settings[0].key, "full.tabSize");

        let bars = reg.status_bar_items();
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].id, "full.bar");
    }
}

#[cfg(test)]
mod prop {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::manifest::Manifest;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn tier(i: u8) -> PrecedenceTier {
        match i % 4 {
            0 => PrecedenceTier::Fallback,
            1 => PrecedenceTier::Default,
            2 => PrecedenceTier::Extend,
            _ => PrecedenceTier::Override,
        }
    }

    proptest! {
        // For a stream of (cmd_id, tier) ingests with DISTINCT (id,tier) pairs, the winning title
        // for each id equals the highest-tier entry's title — matching an independent fold oracle.
        #[test]
        fn highest_tier_wins_per_id(entries in proptest::collection::vec((0u8..4, 0u8..6), 0..30)) {
            // Deduplicate to distinct (id,tier) so no same-tier collision occurs.
            let mut seen = std::collections::BTreeSet::new();
            let entries: Vec<(u8, u8)> = entries.into_iter()
                .filter(|(t, id)| seen.insert((*t, *id)))
                .collect();

            let mut reg = Registry::new();
            let mut oracle: BTreeMap<u8, (PrecedenceTier, String)> = BTreeMap::new();
            for (ti, id) in &entries {
                let title = format!("ext{ti}");
                let src = format!(
                    r#"{{"id":"e{ti}{id}","version":"1.0.0","contributes":{{"commands":[{{"id":"c{id}","title":"{title}"}}]}}}}"#
                );
                let m = Manifest::parse(&src).unwrap().0;
                reg.ingest(&m, tier(*ti)).unwrap();
                let e = oracle.entry(*id).or_insert((PrecedenceTier::Fallback, String::new()));
                if tier(*ti) >= e.0 { *e = (tier(*ti), title); }
            }
            for c in reg.commands() {
                let id: u8 = c.id.trim_start_matches('c').parse().unwrap();
                prop_assert_eq!(&c.title, &oracle[&id].1);
            }
        }
    }
}
