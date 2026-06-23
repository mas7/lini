//! The pure deep-merge core: layer two TOML tables, with the over-layer winning per leaf.

/// Deep-merge `over` into `base` in place. Tables merge **recursively**; every other value kind
/// (scalars and arrays) **replaces** the value already in `base` (the over-layer wins). A key present
/// only in `over` is inserted; a key present only in `base` is left untouched.
///
/// This is the layering primitive for [`crate::Config::load`]: applying it left-to-right over
/// `defaults → user → workspace` yields a single table where, on every leaf, the latest non-table
/// layer wins. It is pure and total — it never reads I/O and never panics.
pub fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, over_value) in over {
        match (base.get_mut(&key), over_value) {
            // Two tables at the same key: recurse so nested keys merge instead of the whole subtree
            // being replaced.
            (Some(toml::Value::Table(base_sub)), toml::Value::Table(over_sub)) => {
                merge(base_sub, over_sub);
            }
            // Any other shape (scalar, array, or a table replacing a scalar / vice versa): the
            // over-layer replaces the base value wholesale.
            (_, over_value) => {
                base.insert(key, over_value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn table(src: &str) -> toml::Table {
        src.parse().unwrap()
    }

    #[test]
    fn over_scalar_replaces_base_scalar() {
        let mut base = table("a = 1\nb = 2\n");
        merge(&mut base, table("b = 99\n"));
        assert_eq!(base["a"].as_integer(), Some(1));
        assert_eq!(base["b"].as_integer(), Some(99));
    }

    #[test]
    fn over_inserts_disjoint_keys() {
        let mut base = table("a = 1\n");
        merge(&mut base, table("b = 2\n"));
        assert_eq!(base["a"].as_integer(), Some(1));
        assert_eq!(base["b"].as_integer(), Some(2));
    }

    #[test]
    fn nested_tables_merge_recursively() {
        let mut base = table("[settings]\nfont = \"mono\"\nsize = 12\n");
        merge(&mut base, table("[settings]\nsize = 14\n"));
        let s = base["settings"].as_table().unwrap();
        // The over-layer changed only `size`; `font` from the base survives.
        assert_eq!(s["font"].as_str(), Some("mono"));
        assert_eq!(s["size"].as_integer(), Some(14));
    }

    #[test]
    fn arrays_replace_not_concatenate() {
        let mut base = table("xs = [1, 2, 3]\n");
        merge(&mut base, table("xs = [4]\n"));
        let xs = base["xs"].as_array().unwrap();
        assert_eq!(xs.len(), 1);
        assert_eq!(xs[0].as_integer(), Some(4));
    }

    #[test]
    fn table_replaces_scalar_when_shapes_differ() {
        let mut base = table("k = 1\n");
        merge(&mut base, table("[k]\ninner = 2\n"));
        assert!(base["k"].is_table());
        assert_eq!(base["k"].as_table().unwrap()["inner"].as_integer(), Some(2));
    }

    #[test]
    fn empty_over_is_identity() {
        let mut base = table("[settings]\nfont = \"mono\"\n[ui]\ntheme = \"dark\"\n");
        let snapshot = base.clone();
        merge(&mut base, toml::Table::new());
        assert_eq!(base, snapshot);
    }

    // ---- proptest: deep-merge precedence over random nested tables ----

    use proptest::collection::vec;
    use proptest::prelude::*;

    /// Recursively walk `t`, calling `f(dotted_path, leaf_value)` on every non-table leaf.
    fn for_each_leaf(t: &toml::Table, prefix: &str, f: &mut impl FnMut(String, &toml::Value)) {
        for (k, v) in t {
            let path = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            match v {
                toml::Value::Table(sub) => for_each_leaf(sub, &path, f),
                _ => f(path, v),
            }
        }
    }

    /// Look up a dotted path in a table, returning the leaf if present (and non-table).
    fn leaf_at<'a>(t: &'a toml::Table, path: &str) -> Option<&'a toml::Value> {
        let mut cur = t;
        let mut segments = path.split('.').peekable();
        while let Some(seg) = segments.next() {
            let value = cur.get(seg)?;
            if segments.peek().is_none() {
                return Some(value);
            }
            cur = value.as_table()?;
        }
        None
    }

    /// A leaf value: a scalar or an array (arrays replace wholesale, like scalars).
    fn leaf_strategy() -> impl Strategy<Value = toml::Value> {
        prop_oneof![
            (0i64..100).prop_map(toml::Value::Integer),
            "[a-z]{0,4}".prop_map(toml::Value::String),
            any::<bool>().prop_map(toml::Value::Boolean),
            vec(0i64..10, 0..3).prop_map(|xs| toml::Value::Array(
                xs.into_iter().map(toml::Value::Integer).collect()
            )),
        ]
    }

    /// A random nested TOML table over a small fixed key alphabet (so layers share keys often).
    fn table_strategy() -> impl Strategy<Value = toml::Table> {
        let keys = "[a-c]";
        let leaf = (keys, leaf_strategy()).prop_map(|(k, v)| (k, v));
        leaf.prop_recursive(3, 12, 3, move |inner| {
            prop_oneof![
                (keys, leaf_strategy()).prop_map(|(k, v)| (k, v)),
                (keys, vec(inner, 0..3)).prop_map(|(k, entries)| {
                    let sub: toml::Table = entries.into_iter().collect();
                    (k, toml::Value::Table(sub))
                }),
            ]
        })
        .prop_map(|(k, v)| {
            let mut t = toml::Table::new();
            t.insert(k, v);
            t
        })
    }

    proptest! {
        /// Layering `defaults → user → workspace` makes the **last** layer that supplies a leaf win on
        /// every leaf path: workspace beats user beats defaults.
        #[test]
        fn workspace_wins_over_user_wins_over_defaults(
            defaults in table_strategy(),
            user in table_strategy(),
            workspace in table_strategy(),
        ) {
            let mut merged = defaults.clone();
            merge(&mut merged, user.clone());
            merge(&mut merged, workspace.clone());

            // For every leaf in the merged result, the value equals the highest-priority layer that
            // carries that leaf path (workspace > user > defaults), UNLESS a higher layer shadowed the
            // path with a table (in which case the leaf no longer exists there — skip it).
            let mut ok = true;
            for_each_leaf(&merged, "", &mut |path, got| {
                let expected = leaf_at(&workspace, &path)
                    .or_else(|| leaf_at(&user, &path))
                    .or_else(|| leaf_at(&defaults, &path));
                if let Some(exp) = expected {
                    if exp != got {
                        ok = false;
                    }
                }
            });
            prop_assert!(ok, "a merged leaf did not match its highest-priority source layer");
        }

        /// An empty over-layer is the identity: merging it changes nothing (no-op layer).
        #[test]
        fn empty_over_layer_is_identity(base in table_strategy()) {
            let mut merged = base.clone();
            merge(&mut merged, toml::Table::new());
            prop_assert_eq!(merged, base);
        }

        /// Over disjoint key sets, merge is a pure union: every leaf of each layer survives unchanged.
        #[test]
        fn disjoint_layers_union_all_leaves(base in table_strategy()) {
            // Build an over-layer under a key the base alphabet never produces, so the sets are disjoint.
            let mut over = toml::Table::new();
            over.insert("z".to_string(), toml::Value::Integer(7));
            let mut merged = base.clone();
            merge(&mut merged, over);

            // Every original base leaf is intact...
            let mut base_intact = true;
            for_each_leaf(&base, "", &mut |path, got| {
                if leaf_at(&merged, &path) != Some(got) {
                    base_intact = false;
                }
            });
            prop_assert!(base_intact, "a base leaf was lost merging a disjoint over-layer");
            // ...and the disjoint over-leaf is present.
            prop_assert_eq!(merged.get("z").and_then(|v| v.as_integer()), Some(7));
        }
    }
}
