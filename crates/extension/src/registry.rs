//! The contribution registry: ingests manifests, dedups colliding ids by precedence tier, and
//! exposes typed queries the Phase-5 `CommandRegistry`/`ThemeSet`/`Keymap` are populated from.
//!
//! Ingests parsed manifests (built-in and future third-party) into a deduplicated, precedence-
//! ordered index of contributions (commands, keybindings, themes, languages, settings, status-bar
//! items). A duplicate id within one precedence tier is a [`RegistryError`]; across tiers the higher
//! tier wins (the lower ingest is a silent no-op). Each kind is keyed by id in a `BTreeMap`, so the
//! typed queries return id-sorted, deterministic order.

use std::collections::BTreeMap;

use crate::error::RegistryError;
use crate::manifest::{
    CommandContribution, KeybindingContribution, LanguageContribution, Manifest,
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
#[derive(Debug, Clone)]
struct Slot<T> {
    tier: PrecedenceTier,
    source_ext: String,
    value: T,
}

/// Insert/replace by precedence: a strictly-higher tier wins, a strictly-lower tier is ignored, a
/// same-tier id collision is a [`RegistryError::DuplicateAtTier`].
fn merge<T>(
    map: &mut BTreeMap<String, Slot<T>>,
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
        _ => {
            map.insert(
                id,
                Slot {
                    tier,
                    source_ext: source_ext.to_string(),
                    value,
                },
            );
            Ok(())
        }
    }
}

/// The aggregate contribution registry.
///
/// Built incrementally via [`Registry::ingest`]; the typed `commands()`/`keybindings()`/… queries
/// return the winning contributions in id-sorted, deterministic order.
#[derive(Debug, Default)]
pub struct Registry {
    commands: BTreeMap<String, Slot<CommandContribution>>,
    keybindings: BTreeMap<String, Slot<KeybindingContribution>>,
    themes: BTreeMap<String, Slot<ThemeContribution>>,
    languages: BTreeMap<String, Slot<LanguageContribution>>,
    settings: BTreeMap<String, Slot<SettingsContribution>>,
    status_bar_items: BTreeMap<String, Slot<StatusBarItemContribution>>,
}

impl Registry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ingest one manifest's contributions at `tier`. A same-tier id collision is an error; across
    /// tiers the higher tier wins (a lower-tier ingest of an already-claimed id is a silent no-op).
    pub fn ingest(&mut self, m: &Manifest, tier: PrecedenceTier) -> Result<(), RegistryError> {
        for c in &m.contributes.commands {
            merge(&mut self.commands, c.id.clone(), tier, &m.id, c.clone())?;
        }
        for k in &m.contributes.keybindings {
            let id = format!("{}@{}", k.key, k.command);
            merge(&mut self.keybindings, id, tier, &m.id, k.clone())?;
        }
        for t in &m.contributes.themes {
            merge(&mut self.themes, t.name.clone(), tier, &m.id, t.clone())?;
        }
        for l in &m.contributes.languages {
            merge(&mut self.languages, l.id.clone(), tier, &m.id, l.clone())?;
        }
        for s in &m.contributes.settings {
            merge(&mut self.settings, s.key.clone(), tier, &m.id, s.clone())?;
        }
        for s in &m.contributes.status_bar_items {
            merge(
                &mut self.status_bar_items,
                s.id.clone(),
                tier,
                &m.id,
                s.clone(),
            )?;
        }
        Ok(())
    }

    /// All winning command contributions (id-sorted, deterministic).
    pub fn commands(&self) -> Vec<&CommandContribution> {
        self.commands.values().map(|s| &s.value).collect()
    }
    /// All winning keybinding contributions (composite-id-sorted, deterministic).
    pub fn keybindings(&self) -> Vec<&KeybindingContribution> {
        self.keybindings.values().map(|s| &s.value).collect()
    }
    /// All winning theme contributions (name-sorted, deterministic).
    pub fn themes(&self) -> Vec<&ThemeContribution> {
        self.themes.values().map(|s| &s.value).collect()
    }
    /// All winning language contributions (id-sorted, deterministic).
    pub fn languages(&self) -> Vec<&LanguageContribution> {
        self.languages.values().map(|s| &s.value).collect()
    }
    /// All winning settings-schema contributions (key-sorted, deterministic).
    pub fn settings(&self) -> Vec<&SettingsContribution> {
        self.settings.values().map(|s| &s.value).collect()
    }
    /// All winning status-bar item contributions (id-sorted, deterministic).
    pub fn status_bar_items(&self) -> Vec<&StatusBarItemContribution> {
        self.status_bar_items.values().map(|s| &s.value).collect()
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

    /// Every contribution KIND round-trips through ingest into its typed, id-sorted query.
    #[test]
    fn all_contribution_kinds_round_trip_sorted() {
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

        // Commands come back id-sorted (BTreeMap order): c.a before c.z.
        let cmds = reg.commands();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].id, "c.a");
        assert_eq!(cmds[1].id, "c.z");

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
