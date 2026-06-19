# Lini IDE — Re-architecture Design

**Date:** 2026-06-18
**Status:** Awaiting review
**Source project:** Claude Design "IDE" → local mirror at `_design_src/` (extracted from `IDE (4).zip`)

## 1. Summary

"Lini" is a single-window, dark-themed, AI-native **IDE prototype**. It currently exists as a
self-contained browser artifact: one ~312 KB `Lini IDE.html` (a 3,215-line `<style>` design
system + a Babel-in-browser bootstrap) that loads 29 `.jsx` files as `text/babel` scripts sharing
browser globals.

This project re-architects that prototype into a **production-grade, modular TypeScript + Vite
application** — faithful to the original pixel-for-pixel and behavior-for-behavior, but with a
clean folder structure, real build, code-splitting, and typed data. The bar the user set:
**"masterpiece in performance, folder structure, efficiency."**

## 2. Goals & non-goals

### Goals
- **Fidelity:** identical look and behavior to the prototype — every surface, theme, animation, and
  interaction. The design is already complete; we are not redesigning it.
- **Performance:** real Vite build (no Babel-in-browser), per-feature code-splitting/lazy-loading,
  memoization so one panel's state change does not re-render the whole IDE, and virtualization for
  the heavy lists/grids.
- **Folder structure:** feature-first layout; one clear responsibility per module; the `window.*`
  global coupling replaced by explicit ESM imports and a small typed context.
- **Efficiency:** tree-shakeable modules, typed single-source-of-truth data layer, design tokens
  lifted into one place, no dead globals.
- **TypeScript** throughout, with shared domain types.
- **Reference implementation:** the codebase is meant to teach. Patterns are consistent and named,
  code is documented to explain the *why*, the shared component library doubles as a catalog
  (Storybook), and the architecture is legible enough that a newcomer can navigate it from the docs
  alone. Quality of the example matters as much as the running app.

### Non-goals
- No redesign, no new features, no backend (the data is intentionally mock).
- No change to the narrative/content of the mock "quill" Laravel repo dataset.
- The design-doc HTMLs (audits/plans/palettes) and screenshots are **reference only** — not ported
  (scope: "runnable IDE app only").

## 3. Source of truth (the mirror)

Everything lives under `_design_src/` (git-ignored build input, kept for reference):

- `_design_src/lini/*.jsx` — the 29 complete source files.
- `_design_src/Lini IDE.html` — the complete host: full CSS (lines 10–3225) + bootstrap + `#root`.

**Load order = dependency order** (from the host's `<script>` tags), which dictates layering:

```
data → components → editor, ai, search, sourcecontrol, diffview, specs, agent, canvas,
social-data, social, community, music-data, music, onboarding, game-data, game,
devhub-data, devhub, spaces, extras, more, more2, more3, deploy, database, tweaks-panel → app
```

`app.jsx` is loaded last and mounts the React tree into `<div id="root">`.

## 4. Architecture

### 4.1 Stack
- **Vite** (build + dev server), **React 18.3**, **TypeScript**.
- **CSS Modules** layered over the original design tokens (kept as plain CSS custom properties).
- No global state library. The prototype prop-drills from one `App` shell; cross-cutting concerns
  (theme/tweaks, sound, the "object focus" overlay) move to small typed React contexts.
- Dev dep: a lightweight virtualization helper (or hand-rolled windowing) for big lists. Keep
  third-party deps minimal; `canvas-confetti` is the only runtime extra the prototype uses.

### 4.2 Folder structure
```
src/
  main.tsx               # entry — mounts <App/> into #root
  app/
    App.tsx              # shell CONTAINER: activity-bar routing, layout, command bar, keyboard map
    objects/             # the "object focus / trail" subsystem currently inside app.jsx
    providers/           # theme/tweaks, sound, object-focus context providers
  components/            # THE ONLY PLACE COMPONENTS ARE DEFINED (shared library) — see §8.1
    primitives/          # atoms: Icon, Kbd, Button, Tag, Spinner, Avatar, Dot, …
    molecules/           # ListRow, Tab, Segmented, Toolbar, Tooltip, Popover, KeyHint, Field, …
    organisms/           # CodeLine, Minimap, DiffRow, DataGrid, NodeCard, TopologyCanvas, Panel, …
    index.ts             # barrel
  lib/                   # pure, unit-tested: highlight(), detectSymbols(), path resolve, audio, theme
  data/                  # typed mock dataset (was data.jsx + *-data.jsx); one barrel per domain
  constants/             # all non-token literals: durations, thresholds, limits, copy keys, ids, …
  styles/
    tokens.css           # :root design tokens + theme variants (single source of truth)
    base.css             # resets, #root sizing, shared element styles
    *.module.css         # styles, owned alongside the shared component or as feature layout
  features/              # CONTAINERS ONLY — state + data wiring; compose shared components, define none
    editor/ canvas/ database/ deploy/ agent/ ai/ spaces/ specs/ search/
    source-control/ community/ devhub/ game/ music/ onboarding/ tweaks/ extras/
  types/                 # File, SpecReq, AgentRun, DbTable, DeployEnv, … shared domain types
```
Features are `React.lazy`-loaded by the shell. A feature folder holds a **container** (state + data
binding + composition of shared components) and its layout CSS module — **never a reusable
presentational component** (those all live in `components/`, §8.1).

### 4.3 Globals → modules mapping

| Old global | New home |
|---|---|
| `window.Icon` (567 uses), `Kbd` | `components/` — named exports, imported everywhere |
| `window.highlight`, `detectSymbols`, `KW`, `FILE_ICON`, `LANG_META` | `lib/` (pure) + `components/` re-export |
| `window.LINI` | `data/lini.ts` (typed); imported, not global |
| `window.SOCIAL/MUSIC/GAME/DEVHUB/SPACES` | `data/<domain>.ts` (lazy-importable) |
| `window.LINI_OBJECTS / OBJ_FLOW / OBJ_STATUS` | `app/objects/` model |
| `window.Editor`, `AIPanel`, `DeployView`, `SpecsPanel`, … (all feature components) | `features/<x>` exports |
| `window.playSound`, `applyTimeTint`, `__liniSound` | `lib/audio.ts`, `lib/theme.ts` |
| `window.ObjectFocus`, `ObjectTrail`, `__liniGoObject` | `app/objects/` + context |
| `window.TweaksPanel`, `TweakSection`, `TweakToggle` | `features/tweaks/` |
| `window.parent.postMessage` / `dispatchEvent` (artifact iframe bridge) | removed/neutralized for standalone |

### 4.4 State & performance
- Theme/tweaks (5 themes, accents, fonts), sound on/off, and the object-focus overlay become typed
  contexts at the shell. Everything else stays colocated feature state (as today).
- `React.memo` on panel roots + stable `useCallback` handlers from the shell so a tweak or one
  panel's local state does not cascade.
- `useMemo` for `detectSymbols`/`highlight` per file; virtualize editor lines, the DB grid rows, and
  long trees/lists.
- Code-split every feature surface; the editor bundle must not pull in music/game/etc.

### 4.5 CSS / tokens
- Lift the `:root` block (shape, motion, semantic hues, the 5 theme palettes) verbatim into
  `styles/tokens.css` — the single source of truth the Tweaks panel drives.
- Split the remaining ~3,000 lines into per-feature CSS Modules, preserving class names where the JSX
  references them (or migrate references alongside). Themes/accents/fonts behave exactly as today.

## 5. Phasing (core-first)

- **Phase 0 — Scaffold:** Vite+TS project, tokens.css + base.css, `#root` mount, fonts, confetti dep,
  lint/format, `npm run dev` boots to an empty themed shell.
- **Phase 1 — Vertical slice (runnable):** `data/` (lini) typed, `components/` (Icon/highlight),
  `lib/`, the `App` shell + activity bar + Explorer + **Editor** working end-to-end. Reviewable,
  runnable app.
- **Phase 2 — Core IDE surfaces:** AI panel, Agent, Source-control/Diff, Specs, Search, Canvas.
- **Phase 3 — Platform surfaces:** Database, Deploy.
- **Phase 4 — Extended surfaces:** Spaces, Community, DevHub, Game, Music, Social, Onboarding,
  Tweaks, Extras, More×3, and the object-focus subsystem.
- **Phase 5 — Polish:** performance pass (memo/virtualize/split verified), full-fidelity diff vs the
  original prototype, cleanup.

Each phase ends runnable and reviewed before the next begins.

## 6. Risks & constraints
- **`app.jsx` is 1,707 lines** (shell + object subsystem) — the largest decomposition; do it
  carefully in Phase 1/4.
- **Artifact iframe bridge** (`window.parent`, `postMessage`, custom events) must be neutralized for a
  standalone app without breaking intra-app event flow.
- **CSS class coupling:** the monolithic stylesheet uses shared class names; splitting must keep JSX
  and CSS in sync (verify visually per feature).
- **Babel-only syntax:** the prototype relies on Babel-standalone defaults; TS/Vite is stricter
  (e.g., implicit globals, non-null assumptions) — conversion will surface latent issues to fix.
- **Fidelity verification** is manual/visual per surface against the original `Lini IDE.html`.

## 7. Verification
- `lib/` pure functions (highlight, symbol detection, path resolution) get unit tests.
- Per phase: `npm run dev` boots clean, `tsc --noEmit` passes, the converted surfaces render and
  behave identically to the original (side-by-side against `_design_src/Lini IDE.html`).
- Phase 5: bundle analysis confirms code-splitting; React DevTools confirms no whole-app re-renders
  on isolated interactions.

## 8. Strict engineering rules (non-negotiable)

These are hard rules. CI fails the build if any is violated; code review rejects exceptions.

### 8.1 One shared component library — features define no components
- **Every presentational component is defined exactly once, in `src/components/`** (atomic layering:
  `primitives` → `molecules` → `organisms`). Features and the shell **import and compose** them.
- **Features (`src/features/*`) contain only containers** — components that own state, bind data, and
  compose shared components. They MUST NOT define a reusable UI component. If a feature seems to need
  a new piece of UI, that piece is generalized and added to `components/` first, then consumed.
- Enforced by lint boundaries (e.g., `eslint-plugin-boundaries` / import zones): `features/**` may not
  export, and may not contain, presentational components; only `components/**` may.
- The shell (`app/`) follows the same rule — it is a container that composes shared components.

### 8.2 No magic values — everything named, nothing hardcoded
- **No magic numbers/strings in components or logic.** Every literal that carries meaning is a named
  constant: visual values → CSS tokens (`styles/tokens.css`); behavioral values (durations,
  thresholds, limits, debounce, sizes used in TS, z-index tiers) → `src/constants/`; content/data →
  the `data/` layer. Allowed bare literals: `0`, `1`, `-1`, `''`, and array indices.
- Enforced by ESLint `no-magic-numbers` (with the minimal allowlist above) + a "no inline hex/px in
  TSX" rule; styling goes through tokens/classNames, never inline literals.

### 8.3 Patterns in, anti-patterns out
- **Required patterns:** container/presentational; composition over inheritance; provider/context for
  cross-cutting state; repository/adapter for the `data/` layer; strategy for language-specific
  syntax tables; barrel exports per layer; pure functions in `lib/`.
- **Banned anti-patterns:** god components (so `app.jsx`'s 1,707 lines get decomposed), prop-drilling
  past one level (use context), duplicated logic (extract to `lib/`/`components/`), inline styles with
  literals, unguarded `dangerouslySetInnerHTML` (wrapped in one audited primitive), `any` types,
  default-exported grab-bags.
- Enforced by ESLint (typescript-eslint strict, complexity/max-lines caps, `import/no-cycle`).

## 9. Testing suite (required)

A real, CI-gated test suite — not an afterthought.

- **Unit (Vitest):** all `lib/` pure functions (highlight, `detectSymbols`, path resolution, theme,
  audio gating); the `data/` adapters; constants integrity.
- **Component (Vitest + React Testing Library):** every shared component in `components/` has tests for
  its props/states/variants/interactions and accessibility roles. This is where the bulk of UI testing
  lives — and because all UI is shared, coverage of `components/` covers the app's UI surface.
- **Container/integration:** each feature container tested for correct composition, state transitions,
  and data binding (mocked `data/`).
- **E2E (Playwright):** key flows per surface (open file → edit, run agent → review diff, DB edit →
  commit, deploy pipeline) on the built app.
- **Gates:** coverage threshold (target ≥ 90% on `lib/` and `components/`), `tsc --noEmit`, ESLint, and
  the full suite must pass in CI on every PR. Visual fidelity checked per surface against the original.

## 10. Open-source readiness

The repo is shipped to the community, so the whole package is exemplary:

- **Repo hygiene:** git from Phase 0, Conventional Commits, semantic versioning, branch protection.
- **Docs:** `README` (what it is, screenshots, quickstart, scripts), `CONTRIBUTING`, `CODE_OF_CONDUCT`,
  `ARCHITECTURE.md` (this design, distilled), `LICENSE` (**MIT**),
  per-layer READMEs where useful, and Storybook (or equivalent) for the shared component library.
- **CI/CD:** GitHub Actions running typecheck + lint + unit/component + E2E + build on every PR;
  release workflow; Dependabot/renovate.
- **DX:** `.editorconfig`, Prettier, pre-commit hooks (lint-staged + typecheck), issue/PR templates,
  `.nvmrc`, fast `npm run dev`.
- **Accessibility & quality:** a11y lint + tests on shared components; bundle-size budget in CI.
