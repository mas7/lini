## Summary

<!-- What does this PR change, and why? -->

## Related

<!-- Link issues / spec / plan tasks (e.g. Closes #123, Task 1.7) -->

## Checklist

- [ ] **Shared components only** — any new UI lives in `src/components/`, not inside a feature
- [ ] **No magic values** — literals go through `src/styles/tokens.css`, `src/constants/`, or `src/data/`
- [ ] **Tests added (TDD)** — unit/integration as appropriate; coverage gates met
- [ ] `cargo xtask check` passes (fmt + clippy + test + preflight)
- [ ] `cargo xtask coverage` passes
- [ ] Conventional Commit title (e.g. `feat(editor): …`)
- [ ] Visual fidelity checked against the original prototype where relevant
