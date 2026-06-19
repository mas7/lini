# Lini IDE — Phase 2: Core IDE Surfaces — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`).

**Goal:** Build the remaining core IDE surfaces (AI, Agent, Specs, Search, Source-control + Diff, Canvas) as shared organisms + feature containers, replacing the lazy placeholders from Phase 1.

**Architecture:** Same as Phase 0+1 (see `2026-06-18-lini-ide-rearchitecture-design.md` + `…-phase0-1-…`). Every surface: (a) its presentational pieces become shared components in `src/components/organisms/` (each `.tsx` + `.module.css` + `.stories.tsx` + `.test.tsx`); (b) a `src/features/<surface>/` **container** owns state and composes shared components + the typed `src/data` accessors; (c) the lazy placeholder in `src/app/App.tsx` is replaced by the real container; (d) the activity bar already routes to it.

**Conventions (unchanged, enforced by CI):** strict TS, no `any`, `no-magic-numbers` on logic (presentational px exempt), import boundaries (`features`→components/lib/data/constants/types/styles; all UI in `src/components`), shared `Icon` API = `name/size/color/className`, CSS Modules + global tokens/keyframes, TDD, coverage ≥90%/≥85% on `src/lib`+`src/components`+`src/data`, Storybook stories per component, fidelity to `_design_src/lini/<file>.jsx`.

**Data:** already ported in Phase 1 (`src/data`): `getChat`, `getAgentSteps`, `getChangeset`, `getAgentRuns`/`getAgentRun`, `getSpec`/`listSpecs`, `getSearchPaths`/`getSemantic`/`getSemanticResults`/`getSearchSuggest`, `getGit*`/`getMerge`. Canvas has its own model in `canvas.jsx` (port that data into `src/data/canvas.ts`).

---

### Task 2.1: AI surface (`ai.jsx` → AIPanel)
**Source:** `_design_src/lini/ai.jsx` (ChatMsg, AgentRun, ChangeCard, ReviewBody, ActivityLog, AIPanel).
- Organisms: `ChatMessage`, `AgentRunSteps`, `ChangeCard` (diff card), `ReviewBody`, `ActivityLog` (+ any small pieces) in `src/components/organisms/`. The `rich()` ref-highlighting becomes a small helper (pure → `src/lib` if logic, or inline in a presentational org). The AI panel composer/tabs use existing molecules (Tab/SegmentedControl/Button).
- Container: `src/features/ai/AIPanel.tsx` (+ hook) — tabs (chat/agent/review/activity), streamed-message state, suggestion chips, composer, agent-mode toggle; reads `getChat`/`getChangeset`/`getAgentSteps`. Wire the editor's `onAsk` to push a chat message (App-level state shared via a context or prop).
- Replace the AI/agent lazy placeholder; tests + stories + coverage; fidelity check.

### Task 2.2: Agent mission-control (`agent.jsx` → AgentPanel/AgentRunView)
**Source:** `_design_src/lini/agent.jsx` (RunCard, AgentPanel, AgentRunView).
- Organisms: `RunCard`, `AgentRunView` (plan steps, changes, activity, verify, footer actions) + status pill.
- Container: `src/features/agent/AgentMissionControl.tsx` — groups runs by status (active/review/failed/queue/recent), open-run state, retry/approve/stop handlers; reads `getAgentRuns`. Replace the agent placeholder.

### Task 2.3: Specs workspace (`specs.jsx` → SpecsPanel/SpecWorkspace2)
**Source:** `_design_src/lini/specs.jsx`.
- Organisms: spec requirement card (met/drift with expected/actual), spec section, task row, coverage badges, the spec sidebar list item.
- Container: `src/features/specs/SpecsWorkspace.tsx` — selected spec, requirement drilldown, tasks; reads `getSpec`/`listSpecs`. Replace the specs placeholder.

### Task 2.4: Search (`search.jsx` → SearchPanel)
**Source:** `_design_src/lini/search.jsx`.
- Organisms: search result row, semantic ("Ask") answer card with ranked locations + strength bar, mode toggle (text/Ask), suggestion list.
- Container: `src/features/search/SearchPanel.tsx` — query state, text vs semantic mode, results from `getSemanticResults`/`getSearchPaths`/`getSearchSuggest`. Replace the search placeholder.

### Task 2.5: Source control + Diff (`sourcecontrol.jsx` + `diffview.jsx`)
**Source:** `_design_src/lini/sourcecontrol.jsx`, `diffview.jsx`.
- Organisms: change-list row (staged/unstaged), branch/commit row, stash row, the `DiffView` (before/after gutters via `Highlighted`), `MergeView` (conflict segments + lini resolution).
- Container: `src/features/source-control/SourceControl.tsx` — branch, changes, incoming/outgoing, stashes, AI commit message; reads `getGit*`/`getMerge`. Replace the source-control placeholder (add it to the activity bar if not present).

### Task 2.6: Canvas (`canvas.jsx` → LiniCanvas)
**Source:** `_design_src/lini/canvas.jsx` (semantic-zoom source map: folders → files → logic; pan/zoom; search).
- Port its model (FILES/FOLDERS/EDGES/FUNCS/positions) into `src/data/canvas.ts` (typed). Node-size/layout constants → `src/constants`.
- Organisms: `CanvasNode` (folder/file/fn variants), `CanvasEdge` (svg path), the search-overlay (reuse molecules). Keep the zoom/pan/build math in the container/hook (or a pure `src/lib/canvas-layout.ts` that's unit-tested).
- Container: `src/features/canvas/LiniCanvas.tsx` — nav levels (folders/expanded/logic/focus), pan/zoom, hover/dim, search→jump. Replace the canvas placeholder (wire from editor "open canvas" / activity bar).

---

### Each task's steps (apply to 2.1–2.6)
- [ ] Read the source `.jsx`. Identify presentational pieces vs state.
- [ ] TDD: failing test for the first organism, then build each organism (tsx+css module+story+test).
- [ ] Build the feature container composing the organisms + data accessors; local state/handlers in a hook if large.
- [ ] Replace the lazy placeholder in `src/app/App.tsx` with the real container (keep it lazy-loaded).
- [ ] Gates: `npm run typecheck`, `npm run lint`, `npm run coverage` (≥ gate), `npm run build`, `npm run build-storybook` green.
- [ ] Fidelity: screenshot the surface and compare to the original.
- [ ] Commit (`feat(<surface>): …`). Two-stage review (spec + quality) before next surface.

## Out of scope (later plans)
- Phase 3: Database, Deploy. Phase 4: Spaces, Community, DevHub, Game, Music, Social, Onboarding, Tweaks UI, Extras, More×3, object-focus subsystem. Phase 5: performance/fidelity polish.
