## Summary

<!-- What does this PR change, and why? -->

## Related

<!-- Link issues / spec / plan tasks (e.g. Closes #123, Task 1.7) -->

## Checklist

- [ ] **Shared components only** — any new UI lives in `src/components/`, not inside a feature
- [ ] **No magic values** — literals go through `src/styles/tokens.css`, `src/constants/`, or `src/data/`
- [ ] **Tests added (TDD)** — unit/component/E2E as appropriate; coverage gates met
- [ ] `npm run typecheck` passes
- [ ] `npm run lint` passes (no boundary or `no-magic-numbers` violations)
- [ ] `npm run test -- --coverage` passes
- [ ] `npm run build` and `npm run e2e` pass
- [ ] Conventional Commit title (e.g. `feat(editor): …`)
- [ ] Visual fidelity checked against the original prototype where relevant
