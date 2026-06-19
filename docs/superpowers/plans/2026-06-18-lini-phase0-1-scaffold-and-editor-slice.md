# Lini IDE — Phase 0 + 1: Scaffold & Editor Vertical Slice — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stand up the Lini IDE as a Vite + React + TypeScript project with the full toolchain, then deliver a runnable vertical slice: design tokens, typed data layer, pure `lib/` functions, the shared component library (primitives → organisms for the editor), the app shell, and a working Editor surface.

**Architecture:** Faithful re-architecture of the browser-global prototype in `_design_src/` into typed ES modules. **All presentational components live in `src/components/` (atomic: primitives → molecules → organisms); features are containers only that compose them.** No magic values (tokens + `src/constants/`); patterns enforced, anti-patterns banned (ESLint, import boundaries). Full test suite (Vitest + RTL + Playwright). See `docs/superpowers/specs/2026-06-18-lini-ide-rearchitecture-design.md`.

**Tech Stack:** Vite 5, React 18.3, TypeScript 5 (strict), Vitest + React Testing Library, Playwright, ESLint (typescript-eslint strict + `eslint-plugin-boundaries` + `no-magic-numbers`), Prettier, Storybook 8, GitHub Actions, MIT license.

## Porting convention (read first)

Implementation bodies are **ported** from the source mirror, not invented. Reference paths are real:
- Components/logic: `_design_src/lini/<file>.jsx`
- Design system CSS + tokens + mount: `_design_src/Lini IDE.html` (single `<style>` block, lines 10–3225; `#root` at line 3228)

**Standard transforms (apply to every port — referenced below as “the standard transforms”):**
1. Drop `const { ... } = React;` and any IIFE `(function(){ … })()` wrapper; use ESM `import`.
2. Replace `window.Icon`/`window.highlight`/`window.FILE_ICON`/`window.Kbd`/`window.LANG_META`/`window.KW` with imports from `components`/`lib`.
3. Replace `window.LINI` (and `L = window.LINI`) and other data globals with imports from `data/`.
4. Delete `window.X = …` assignments and `Object.assign(window, …)`; `export` the symbol instead.
5. Remove the artifact iframe bridge (`window.parent`, `postMessage`, ad-hoc `dispatchEvent`/custom events); route intra-app events through props/context.
6. Extract every meaningful literal to a CSS token or a `src/constants/` constant (see §8.2 of the spec). Allowed bare: `0`, `1`, `-1`, `''`, array indices.
7. Add explicit TypeScript types (no `any`); inline-HTML highlighting goes through one audited primitive (`<Highlighted>`), never raw `dangerouslySetInnerHTML` in features.
8. Presentational JSX moves to `components/`; only state/wiring stays in the feature container.

Each port step lists the source lines and any **extra** transforms beyond the standard set.

---

## PHASE 0 — Scaffold & toolchain

### Task 0.1: Vite + React + TS project skeleton

**Files:**
- Create: `package.json`, `tsconfig.json`, `tsconfig.node.json`, `vite.config.ts`, `index.html`, `src/main.tsx`, `src/app/App.tsx`, `src/vite-env.d.ts`
- Create dirs (with `.gitkeep`): `src/components/{primitives,molecules,organisms}`, `src/lib`, `src/data`, `src/constants`, `src/features`, `src/types`, `src/styles`, `src/app/{providers,objects}`

- [ ] **Step 1: Scaffold with Vite React-TS template**

Run: `npm create vite@latest . -- --template react-ts` then `npm install` (answer “ignore/continue” if the dir is non-empty; it only contains `docs/`, `.git/`, `_design_src/`).

- [ ] **Step 2: Pin React 18.3 and set up the entry**

Set `react`/`react-dom` to `18.3.1` in `package.json`, `npm install`. Replace `src/main.tsx`:

```tsx
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import App from './app/App';
import './styles/tokens.css';
import './styles/base.css';

const rootEl = document.getElementById('root');
if (!rootEl) throw new Error('Root element #root not found');
createRoot(rootEl).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
```

Replace `src/app/App.tsx` with a placeholder:

```tsx
export default function App() {
  return <div className="lini-shell">lini</div>;
}
```

Set `index.html` `<body>` to exactly `<div id="root"></div>` + `<script type="module" src="/src/main.tsx"></script>` (no Babel/UMD tags). Create empty `src/styles/tokens.css` and `src/styles/base.css` for now.

- [ ] **Step 3: Verify dev server boots**

Run: `npm run dev` (then stop it).
Expected: server starts on a localhost port with no errors; page shows “lini”.

- [ ] **Step 4: Verify typecheck**

Add `"typecheck": "tsc --noEmit"` to `package.json` scripts. Run: `npm run typecheck`.
Expected: exits 0, no output.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "chore: scaffold Vite + React 18.3 + TypeScript project"
```

### Task 0.2: Toolchain — lint, format, test runners, hooks

**Files:**
- Create: `.eslintrc.cjs`, `.prettierrc`, `.editorconfig`, `.nvmrc`, `vitest.config.ts`, `vitest.setup.ts`, `playwright.config.ts`, `.husky/pre-commit`
- Modify: `package.json` (devDeps + scripts)

- [ ] **Step 1: Install dev dependencies**

Run:
```bash
npm i -D eslint @typescript-eslint/parser @typescript-eslint/eslint-plugin \
  eslint-plugin-react eslint-plugin-react-hooks eslint-plugin-boundaries \
  prettier eslint-config-prettier vitest @vitest/coverage-v8 jsdom \
  @testing-library/react @testing-library/jest-dom @testing-library/user-event \
  @playwright/test husky lint-staged
```

- [ ] **Step 2: ESLint config enforcing the spec’s hard rules**

Create `.eslintrc.cjs`:

```js
module.exports = {
  root: true,
  parser: '@typescript-eslint/parser',
  parserOptions: { ecmaVersion: 2022, sourceType: 'module', ecmaFeatures: { jsx: true } },
  settings: {
    react: { version: 'detect' },
    'boundaries/elements': [
      { type: 'app', pattern: 'src/app/*' },
      { type: 'features', pattern: 'src/features/*' },
      { type: 'components', pattern: 'src/components/*' },
      { type: 'lib', pattern: 'src/lib/*' },
      { type: 'data', pattern: 'src/data/*' },
      { type: 'constants', pattern: 'src/constants/*' },
      { type: 'types', pattern: 'src/types/*' },
      { type: 'styles', pattern: 'src/styles/*' },
    ],
  },
  plugins: ['@typescript-eslint', 'react', 'react-hooks', 'boundaries'],
  extends: [
    'eslint:recommended',
    'plugin:@typescript-eslint/strict',
    'plugin:react/recommended',
    'plugin:react-hooks/recommended',
    'plugin:boundaries/recommended',
    'prettier',
  ],
  rules: {
    'react/react-in-jsx-scope': 'off',
    '@typescript-eslint/no-explicit-any': 'error',
    'no-magic-numbers': ['error', { ignore: [0, 1, -1], ignoreArrayIndexes: true, enforceConst: true }],
    'max-lines': ['warn', { max: 300, skipBlankLines: true, skipComments: true }],
    'import/no-cycle': 'off',
    // Hard rule 8.1: features may not be imported as component sources by other features;
    // components may not import features/app. Containers (features) compose components.
    'boundaries/element-types': ['error', {
      default: 'disallow',
      rules: [
        { from: 'app', allow: ['features', 'components', 'lib', 'data', 'constants', 'types', 'styles'] },
        { from: 'features', allow: ['components', 'lib', 'data', 'constants', 'types', 'styles'] },
        { from: 'components', allow: ['components', 'lib', 'constants', 'types', 'styles'] },
        { from: 'lib', allow: ['lib', 'constants', 'types'] },
        { from: 'data', allow: ['data', 'constants', 'types'] },
      ],
    }],
  },
};
```

- [ ] **Step 3: Prettier, editorconfig, nvmrc**

Create `.prettierrc`: `{ "singleQuote": true, "semi": true, "trailingComma": "all", "printWidth": 100 }`
Create `.editorconfig` (utf-8, lf, 2-space indent, trim trailing whitespace).
Create `.nvmrc` with `20`.

- [ ] **Step 4: Vitest + RTL setup**

Create `vitest.config.ts`:

```ts
import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  test: {
    environment: 'jsdom',
    globals: true,
    setupFiles: './vitest.setup.ts',
    coverage: {
      provider: 'v8',
      include: ['src/lib/**', 'src/components/**', 'src/data/**'],
      thresholds: { lines: 90, functions: 90, branches: 85, statements: 90 },
    },
  },
});
```

Create `vitest.setup.ts`: `import '@testing-library/jest-dom';`

- [ ] **Step 5: Playwright + scripts + husky**

Create `playwright.config.ts` (testDir `e2e`, `webServer` running `npm run preview`, baseURL the preview port).
Add `package.json` scripts:
```json
"lint": "eslint . --ext .ts,.tsx",
"format": "prettier --write .",
"test": "vitest run",
"test:watch": "vitest",
"coverage": "vitest run --coverage",
"e2e": "playwright test",
"build": "tsc -b && vite build",
"preview": "vite preview"
```
Run `npx husky init`; set `.husky/pre-commit` to `npx lint-staged`. Add to `package.json`:
```json
"lint-staged": { "*.{ts,tsx}": ["eslint --fix", "prettier --write"] }
```

- [ ] **Step 6: Verify lint + test runner work on empty project**

Run: `npm run lint` (expect 0 errors) and `npm run test` (expect “no test files”, exit 0).

- [ ] **Step 7: Commit**

```bash
git add -A
git commit -m "chore: add eslint(strict+boundaries+no-magic-numbers), prettier, vitest, playwright, husky"
```

### Task 0.3: Design tokens, base styles, fonts, confetti

**Files:**
- Create: `src/styles/tokens.css`, `src/styles/base.css`
- Modify: `index.html` (Google Fonts links), `package.json` (canvas-confetti)
- Test: `e2e/smoke.spec.ts`

- [ ] **Step 1: Write the failing smoke E2E**

Create `e2e/smoke.spec.ts`:

```ts
import { test, expect } from '@playwright/test';

test('shell boots with dark token background applied', async ({ page }) => {
  await page.goto('/');
  const bg = await page.evaluate(() =>
    getComputedStyle(document.documentElement).getPropertyValue('--bg').trim(),
  );
  expect(bg).toBe('#0a0a0b');
});
```

- [ ] **Step 2: Run it to verify it fails**

Run: `npm run build && npm run e2e -- smoke`
Expected: FAIL (`--bg` is empty; tokens not added yet).

- [ ] **Step 3: Extract tokens**

Copy the `:root{ … }` token block from `_design_src/Lini IDE.html` **lines 12–89** into `src/styles/tokens.css`, then append the four theme override blocks: `[data-theme="carbon"]` (93–124), `[data-theme="nocturne"]` (126–157), `[data-theme="tide"]` (159–190), `[data-theme="daylight"]` (192–224). Copy verbatim — these ARE the design-token source of truth. (Standard transform 6 does not apply to this file; it is the token definition.)

- [ ] **Step 4: Base styles + fonts + confetti**

Into `src/styles/base.css` copy the global element rules: resets, `#root{height:100vh;width:100vw}` (line 240), `body`/font-family defaults, scrollbar styling, and shared keyframes used app-wide (e.g. `.spin`, `.spin2`, `.pulse`, `.log-live`). Add the Google Fonts `<link>` tags (Geist Mono, Spline Sans Mono, IBM Plex Mono, Victor Mono) from `_design_src/Lini IDE.html` into `index.html` `<head>`. Run `npm i canvas-confetti && npm i -D @types/canvas-confetti`.

- [ ] **Step 5: Run the smoke test to verify it passes**

Run: `npm run build && npm run e2e -- smoke`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat(styles): add design tokens, themes, base styles, fonts, confetti"
```

### Task 0.4: Open-source scaffolding

**Files:**
- Create: `LICENSE`, `README.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `ARCHITECTURE.md`, `.github/workflows/ci.yml`, `.github/ISSUE_TEMPLATE/{bug_report,feature_request}.md`, `.github/pull_request_template.md`, `.storybook/main.ts`, `.storybook/preview.ts`
- Modify: `package.json` (Storybook deps + scripts)

- [ ] **Step 1: License + community docs**

Create `LICENSE` = MIT (copyright holder “Lini contributors”, year 2026). Create `README.md` (what Lini is, screenshot placeholder referencing `_design_src/screenshots/`, quickstart `npm i && npm run dev`, scripts table, link to `ARCHITECTURE.md`). Create `CONTRIBUTING.md` (the §8 hard rules restated as contributor rules: shared-components-only, no magic values, TDD, conventional commits) and `CODE_OF_CONDUCT.md` (Contributor Covenant). Create `ARCHITECTURE.md` distilled from the spec (layers, folder map, globals→modules table).

- [ ] **Step 2: CI workflow**

Create `.github/workflows/ci.yml` running on PR + push: setup-node (from `.nvmrc`), `npm ci`, `npm run typecheck`, `npm run lint`, `npm run test -- --coverage`, `npm run build`, `npx playwright install --with-deps`, `npm run e2e`.

- [ ] **Step 3: Storybook for the component catalog**

Run `npx storybook@latest init --type react_vite --yes`. Confirm `npm run storybook` boots. Configure `.storybook/preview.ts` to import `../src/styles/tokens.css` and `../src/styles/base.css` so stories render on the real design system.

- [ ] **Step 4: Issue/PR templates**

Create bug/feature issue templates and a PR template whose checklist includes “new UI lives in `components/`, not in a feature”, “no magic values”, “tests added”, “typecheck+lint+e2e pass”.

- [ ] **Step 5: Verify Storybook builds**

Run: `npm run build-storybook`
Expected: builds with no errors.

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "docs: add MIT license, README, CONTRIBUTING, ARCHITECTURE, CI, Storybook, templates"
```

---

## PHASE 1 — Vertical slice (data → lib → components → shell → Editor)

### Task 1.1: Shared domain types

**Files:**
- Create: `src/types/index.ts`
- Test: `src/types/index.test-d.ts` (type-only)

- [ ] **Step 1: Define types from the dataset shapes**

From `_design_src/lini/data.jsx` derive and `export` interfaces: `Lang` (union: `'tsx'|'ts'|'py'|'sql'|'md'|'php'|'blade'|'json'|'env'|'css'|'pkg'`), `SourceFile` (`id,name,path,lang,dirty,lines:string[]`, optional `ghost,gitLines,cov,blame,errorLine,error`), `TreeNode` (`t:'dir'|'file'`, `name`, `children?`, `id?`, `lang?`, `git?`), `SpecRequirement`, `SpecSection`, `Spec`, `AgentRun`, `AgentStep`, `ChangeSetFile`, `GitBranch`, `GitChange`, `Model`. Use exact property names from the source (e.g. `gitLines`, `cov`, `blame`).

- [ ] **Step 2: Add a compile-time shape assertion**

Create `src/types/index.test-d.ts` asserting a sample literal conforms to `SourceFile` and `TreeNode` (use `satisfies`).

- [ ] **Step 3: Verify typecheck passes**

Run: `npm run typecheck`
Expected: exits 0.

- [ ] **Step 4: Commit**

```bash
git add -A && git commit -m "feat(types): add shared domain types for the lini dataset"
```

### Task 1.2: Constants (magic-value extraction targets)

**Files:**
- Create: `src/constants/editor.ts`, `src/constants/timing.ts`, `src/constants/layout.ts`, `src/constants/index.ts`
- Test: `src/constants/constants.test.ts`

- [ ] **Step 1: Write the failing test**

Create `src/constants/constants.test.ts`:

```ts
import { describe, it, expect } from 'vitest';
import { EDITOR } from './editor';
import { TIMING } from './timing';

describe('constants', () => {
  it('defines editor line height', () => {
    expect(EDITOR.LINE_HEIGHT_PX).toBe(26);
  });
  it('defines named animation/interaction timings', () => {
    expect(TIMING.INLINE_EDIT_THINK_MS).toBe(650);
    expect(TIMING.JUMP_FLASH_MS).toBe(1200);
    expect(TIMING.COLLAB_TICK_MS).toBe(2200);
    expect(TIMING.BLUR_COMMIT_MS).toBe(120);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/constants`
Expected: FAIL (modules not found).

- [ ] **Step 3: Implement constants**

Create `src/constants/editor.ts`:
```ts
export const EDITOR = {
  LINE_HEIGHT_PX: 26,
  SCROLL_SYMBOL_OFFSET_RATIO: 0.25,
  MIN_AC_QUERY_LEN: 2,
  MAX_AC_SUGGESTIONS: 7,
} as const;
```
Create `src/constants/timing.ts`:
```ts
export const TIMING = {
  INLINE_EDIT_THINK_MS: 650,
  JUMP_FLASH_MS: 1200,
  COLLAB_TICK_MS: 2200,
  BLUR_COMMIT_MS: 120,
} as const;
```
Create `src/constants/layout.ts` for floating-layer/z-index tiers and node sizes (port `NW,NH,FW,FH,CX,CY` from `canvas.jsx` later phases; for now include only what Phase 1 uses). Create `src/constants/index.ts` barrel re-exporting all.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/constants`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(constants): add named editor/timing/layout constants"
```

### Task 1.3: Typed data layer (repository pattern)

**Files:**
- Create: `src/data/lini.ts`, `src/data/index.ts`
- Test: `src/data/lini.test.ts`

- [ ] **Step 1: Write the failing test**

Create `src/data/lini.test.ts`:

```ts
import { describe, it, expect } from 'vitest';
import { getFile, getTree, listSpecs } from './index';

describe('lini data repository', () => {
  it('returns the AuthController file with its lines', () => {
    const f = getFile('app');
    expect(f?.name).toBe('AuthController.php');
    expect(f?.lang).toBe('php');
    expect(f?.lines.length).toBeGreaterThan(10);
  });
  it('exposes the project tree rooted at app/', () => {
    const tree = getTree();
    expect(tree[0].t).toBe('dir');
    expect(tree.some((n) => n.name === 'routes')).toBe(true);
  });
  it('lists specs including authentication', () => {
    expect(listSpecs().some((s) => s.id === 'auth')).toBe(true);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/data`
Expected: FAIL (modules not found).

- [ ] **Step 3: Port the dataset, typed, behind a repository**

Port the data objects from `_design_src/lini/data.jsx` (`FILES, TREE, SPEC, SPECS_LIST, SRC, AGENT_STEPS, CHANGESET, CHAT, MODELS, TERM, SEARCH_*, SEMANTIC, GIT_*, MERGE, AGENT_RUNS`) into `src/data/lini.ts` as typed `const` data (types from Task 1.1). Apply standard transforms 3–4 (no `window.LINI`). Export typed accessor functions (repository pattern) from `src/data/index.ts`: `getFile(id)`, `getTree()`, `getSrc(name)`, `listSpecs()`, `getSpec()`, `getAgentRuns()`, `getModels()`, `getGit()`, etc. Components consume accessors, never the raw objects.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/data`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(data): typed lini dataset behind a repository"
```

### Task 1.4: lib — syntax highlighter (strategy per language)

**Files:**
- Create: `src/lib/keywords.ts`, `src/lib/highlight.ts`, `src/lib/index.ts`
- Test: `src/lib/highlight.test.ts`

- [ ] **Step 1: Write the failing test**

Create `src/lib/highlight.test.ts`:

```ts
import { describe, it, expect } from 'vitest';
import { highlight } from './highlight';

describe('highlight', () => {
  it('renders empty line as nbsp', () => {
    expect(highlight('', 'ts')).toBe('&nbsp;');
  });
  it('marks keywords with t-kw', () => {
    expect(highlight('const x = 1', 'ts')).toContain('class="t-kw"');
  });
  it('marks strings with t-str and escapes html', () => {
    const out = highlight('const s = "<b>"', 'ts');
    expect(out).toContain('class="t-str"');
    expect(out).toContain('&lt;b&gt;');
  });
  it('uses # comment for python', () => {
    expect(highlight('# note', 'py')).toContain('class="t-com"');
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/lib/highlight`
Expected: FAIL.

- [ ] **Step 3: Port highlighter + keyword tables**

Port `KW` (+ `DEF_KW`) into `src/lib/keywords.ts` as typed `Record<Lang, Set<string>>` (strategy table). Port `escH` + `highlight` into `src/lib/highlight.ts` (pure; signature `highlight(line: string, lang: Lang): string`). Source: `_design_src/lini/components.jsx`. Apply standard transforms 1,4,7. Barrel from `src/lib/index.ts`.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/lib/highlight`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(lib): port pure syntax highlighter with per-language keyword strategy"
```

### Task 1.5: lib — symbol detection

**Files:**
- Create: `src/lib/symbols.ts`
- Modify: `src/lib/index.ts`
- Test: `src/lib/symbols.test.ts`

- [ ] **Step 1: Write the failing test**

Create `src/lib/symbols.test.ts`:

```ts
import { describe, it, expect } from 'vitest';
import { detectSymbols } from './symbols';

describe('detectSymbols', () => {
  it('finds a python function and its block end', () => {
    const lines = ['def login(email):', '    return token', '', 'x = 1'];
    const syms = detectSymbols(lines, 'py');
    expect(syms[0]).toMatchObject({ name: 'login', kind: 'fn', line: 0 });
    expect(syms[0].endLine).toBe(1);
  });
  it('finds a JS const symbol', () => {
    const syms = detectSymbols(['const App = () => {', '};'], 'ts');
    expect(syms[0]).toMatchObject({ name: 'App', kind: 'const' });
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/lib/symbols`
Expected: FAIL.

- [ ] **Step 3: Port symbol detection**

Port `detectSymbols` + `blockEnd` into `src/lib/symbols.ts` from `_design_src/lini/editor.jsx` (lines ~6–40). Typed `Symbol` interface (`name,kind:'fn'|'class'|'const'|'table',line,indent,endLine`). Standard transforms 1,4,7. Re-export from `src/lib/index.ts`.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/lib/symbols`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(lib): port symbol detection"
```

### Task 1.6: lib — editor transforms & lookups

**Files:**
- Create: `src/lib/editor-ops.ts`
- Modify: `src/lib/index.ts`
- Test: `src/lib/editor-ops.test.ts`

- [ ] **Step 1: Write the failing test**

Create `src/lib/editor-ops.test.ts`:

```ts
import { describe, it, expect } from 'vitest';
import { transformEdit, resolvePath, refsFor } from './editor-ops';

describe('editor ops', () => {
  it('inserts a rate-limit guard for python on a rate-limit instruction', () => {
    const out = transformEdit(['    user = find()'], 'add rate limit', 'py');
    expect(out[0]).toContain('check(');
    expect(out[0]).toContain('# spec 2.3');
  });
  it('resolves a relative import path to a known file id', () => {
    expect(resolvePath('"./api"')).toBe('api');
    expect(resolvePath('react')).toBeNull();
  });
  it('returns a stable ref count for a known symbol', () => {
    expect(refsFor('login')).toBe(4);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/lib/editor-ops`
Expected: FAIL.

- [ ] **Step 3: Port the helpers**

Port `transformEdit`, `resolvePath`, `inlineVals`, `refsFor`, `specFor`, `docFor`, `DOCS`, `DEF_SRC` into `src/lib/editor-ops.ts` from `_design_src/lini/editor.jsx`. Standard transforms 1,4,6,7 (move the `known` ref-count map and the `map` path table into module consts; they are data, not magic numbers in logic). Re-export from `src/lib/index.ts`.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/lib/editor-ops`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(lib): port editor transforms, path resolution, and doc lookups"
```

### Task 1.7: components/primitives — Icon, Kbd, and atoms

**Files:**
- Create: `src/components/primitives/Icon.tsx`, `Icon.module.css`, `Icon.stories.tsx`, `Icon.test.tsx`; `Kbd.tsx`, `Spinner.tsx`, `Dot.tsx`, `Tag.tsx`, `Button.tsx` (+ each `.module.css`, `.stories.tsx`, `.test.tsx`); `src/components/primitives/index.ts`
- Modify: `src/components/index.ts`

- [ ] **Step 1: Write the failing Icon test**

Create `src/components/primitives/Icon.test.tsx`:

```tsx
import { render } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { Icon } from './Icon';

describe('Icon', () => {
  it('renders an svg with the requested size', () => {
    const { container } = render(<Icon n="check" s={20} />);
    const svg = container.querySelector('svg');
    expect(svg).toBeInTheDocument();
    expect(svg).toHaveAttribute('width', '20');
  });
  it('falls back to the dot glyph for an unknown name', () => {
    const { container } = render(<Icon n={'nope' as never} />);
    expect(container.querySelector('path')).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/components/primitives/Icon`
Expected: FAIL.

- [ ] **Step 3: Port Icon + FILE_ICON; build the atoms**

Port `PATHS`, `Icon`, `FILE_ICON` into `src/components/primitives/Icon.tsx` from `_design_src/lini/components.jsx`. Type props: `{ n: IconName; s?: number; c?: string; cls?: string; style?: CSSProperties }` where `IconName = keyof typeof PATHS`. Default size goes to a named constant. Standard transforms 1,4,7. Then create `Kbd` (port from components.jsx), and small atoms reused by the editor/shell: `Spinner` (the `.spin2` markup), `Dot` (status dot), `Tag` (pill label), `Button` (the recurring icon+label button — variants `primary|ghost|default` mapped to existing CSS classes). Each atom: `.module.css` (lift the matching rules from the stylesheet), a Storybook story covering variants, and a test. Barrel via `src/components/primitives/index.ts` and `src/components/index.ts`.

- [ ] **Step 4: Run tests + typecheck + lint**

Run: `npm run test -- src/components/primitives && npm run typecheck && npm run lint`
Expected: PASS / 0 errors.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(components): add Icon + atom primitives (Kbd, Spinner, Dot, Tag, Button)"
```

### Task 1.8: components/molecules — FileGlyph, Tabs, Toolbar, Tooltip, KeyHint, TreeRow

**Files:**
- Create under `src/components/molecules/`: `FileGlyph`, `Tab`, `SegmentedControl`, `Toolbar`, `HoverCard`, `KeyHint`, `TreeRow` (each `.tsx` + `.module.css` + `.stories.tsx` + `.test.tsx`); `index.ts`
- Modify: `src/components/index.ts`

- [ ] **Step 1: Write a failing FileGlyph test**

Create `src/components/molecules/FileGlyph.test.tsx`:

```tsx
import { render, screen } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { FileGlyph } from './FileGlyph';

describe('FileGlyph', () => {
  it('shows the language label for a known lang', () => {
    render(<FileGlyph lang="ts" />);
    expect(screen.getByText('TS')).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/components/molecules/FileGlyph`
Expected: FAIL.

- [ ] **Step 3: Build the molecules**

Port `FileGlyph` + `LANG_META` from `_design_src/lini/app.jsx` (top) into `src/components/molecules/FileGlyph.tsx`. Build `Tab`/`SegmentedControl` (the `.dv2-seg`/tab strip patterns), `Toolbar`, `HoverCard` (the `.hovercard` tooltip), `KeyHint` (the `.kk`/`.kbd-mini` key combos), and `TreeRow` (one explorer row: glyph + name + git badge + chevron) — all from the recurring markup in `app.jsx`/`editor.jsx`. Each is presentational, prop-driven, with its CSS module lifted from the stylesheet, a story, and a test. Standard transforms throughout.

- [ ] **Step 4: Run tests + lint**

Run: `npm run test -- src/components/molecules && npm run lint`
Expected: PASS / 0 errors.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(components): add molecule components (FileGlyph, Tab, Toolbar, HoverCard, KeyHint, TreeRow)"
```

### Task 1.9: components/organisms — Editor presentational pieces

**Files:**
- Create under `src/components/organisms/`: `Highlighted` (the single audited `dangerouslySetInnerHTML` wrapper), `CodeLine`, `GhostLine`, `Minimap`, `CodeLens`, `InlineEdit`, `PeekDef`, `SelectionBar`, `Breadcrumb`, `CollabCursor`, `EditorEmpty` (each `.tsx` + `.module.css` + `.stories.tsx` + `.test.tsx`); `index.ts`
- Modify: `src/components/index.ts`

- [ ] **Step 1: Write failing tests for Highlighted + CodeLine**

Create `src/components/organisms/Highlighted.test.tsx`:

```tsx
import { render } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { Highlighted } from './Highlighted';

describe('Highlighted', () => {
  it('renders highlighted html for a line', () => {
    const { container } = render(<Highlighted line="const x = 1" lang="ts" />);
    expect(container.querySelector('.t-kw')).toBeInTheDocument();
  });
});
```

Create `src/components/organisms/CodeLine.test.tsx` asserting it renders the line number gutter and the highlighted source for a given `index`/`line`/`lang`, and calls `onAsk` when the explain (`?`) affordance is clicked.

- [ ] **Step 2: Run to verify they fail**

Run: `npm run test -- src/components/organisms`
Expected: FAIL.

- [ ] **Step 3: Build the organisms (all shared, prop-driven)**

`Highlighted` wraps `lib/highlight` and is the ONLY component allowed to use `dangerouslySetInnerHTML`. Port the remaining editor sub-UI from `_design_src/lini/editor.jsx` as standalone presentational components, each receiving data + callbacks via props (no editor state inside them):
- `CodeLine` — gutter (breakpoint, fold caret, `?` explain, line no), gitbar, source via `Highlighted`, blame, fold badge, error inline, breakpoint value.
- `GhostLine`, `Minimap`, `CodeLens`, `InlineEdit`, `PeekDef`, `SelectionBar`, `Breadcrumb`, `CollabCursor`, `EditorEmpty`.
Each gets its CSS module (lifted from the stylesheet), a story exercising its states, and a test. All timing/size literals come from `src/constants`. Standard transforms throughout.

- [ ] **Step 4: Run tests + lint + typecheck**

Run: `npm run test -- src/components/organisms && npm run lint && npm run typecheck`
Expected: PASS / 0 errors.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(components): add editor organism components (CodeLine, Minimap, CodeLens, InlineEdit, PeekDef, ...)"
```

### Task 1.10: app/providers — Theme/Tweaks context

**Files:**
- Create: `src/app/providers/ThemeProvider.tsx`, `src/app/providers/useTheme.ts`, `src/app/providers/index.ts`
- Test: `src/app/providers/ThemeProvider.test.tsx`

- [ ] **Step 1: Write the failing test**

Create `src/app/providers/ThemeProvider.test.tsx`:

```tsx
import { render, act } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { ThemeProvider } from './ThemeProvider';
import { useTheme } from './useTheme';

function Probe() {
  const { theme, setTheme } = useTheme();
  return <button onClick={() => setTheme('carbon')}>{theme}</button>;
}

describe('ThemeProvider', () => {
  it('defaults to kundalini (no data-theme attribute)', () => {
    render(<ThemeProvider><Probe /></ThemeProvider>);
    expect(document.documentElement.hasAttribute('data-theme')).toBe(false);
  });
  it('sets data-theme when a non-default theme is chosen', () => {
    const { getByRole } = render(<ThemeProvider><Probe /></ThemeProvider>);
    act(() => getByRole('button').click());
    expect(document.documentElement.getAttribute('data-theme')).toBe('carbon');
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/app/providers`
Expected: FAIL.

- [ ] **Step 3: Implement the provider**

Port the theme/tweak application logic from `_design_src/lini/app.jsx` lines ~1066–1080 into a typed context: state `{ theme, accent, font, skin }` with setters; an effect mirroring the original — `theme==='kundalini'` removes `data-theme` else sets it; `skin!=='none'` sets `data-skin`; accent/font as documented. `useTheme()` throws if used outside the provider. Theme/accent/font option lists become typed constants (move the `THEME_META/ACCENTS/FONTS` data from `app.jsx` into `src/data/` or `src/constants/`).

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/app/providers`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(app): add Theme/Tweaks provider mirroring documentElement attributes"
```

### Task 1.11: app shell — ActivityBar, Explorer, layout, keyboard map

**Files:**
- Create: `src/app/App.tsx` (replace placeholder), `src/app/ActivityBar.tsx`, `src/app/Explorer.tsx`, `src/app/useKeyboardMap.ts`, `src/app/App.module.css`
- Test: `src/app/App.test.tsx`

Note: `ActivityBar`/`Explorer` are shell **containers** (own routing/selection state, compose shared components). Their rows/icons come from `components/`.

- [ ] **Step 1: Write the failing shell test**

Create `src/app/App.test.tsx`:

```tsx
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, it, expect } from 'vitest';
import App from './App';

describe('App shell', () => {
  it('renders the explorer with project files', async () => {
    render(<App />);
    expect(await screen.findByText('AuthController.php')).toBeInTheDocument();
  });
  it('opens a file into the editor when clicked', async () => {
    render(<App />);
    await userEvent.click(await screen.findByText('AuthController.php'));
    expect(await screen.findByText(/namespace App/)).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/app/App`
Expected: FAIL.

- [ ] **Step 3: Build the shell**

Replace `src/app/App.tsx`: wrap in `ThemeProvider`; render `ActivityBar` (the left rail of surface icons — for this slice, Explorer + Editor active; other surfaces are lazy-loaded placeholders) + `Explorer` (file tree from `getTree()` using `TreeRow`, tracking open-file state) + the Editor feature (Task 1.12) + a center fallback. Port layout markup/classes from `_design_src/lini/app.jsx` (shell region). `useKeyboardMap` registers ⌘P/⌘K/⌘J handlers (commands as named constants). Surfaces beyond Editor use `React.lazy` + `Suspense` stubs so code-splitting is real from day one. Standard transforms; all UI from `components/`.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/app/App`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(app): build shell with activity bar, explorer, layout, keyboard map"
```

### Task 1.12: features/editor — Editor container

**Files:**
- Create: `src/features/editor/EditorContainer.tsx`, `src/features/editor/useEditorState.ts`, `src/features/editor/index.ts`, `src/features/editor/EditorContainer.module.css`
- Test: `src/features/editor/EditorContainer.test.tsx`

- [ ] **Step 1: Write the failing container test**

Create `src/features/editor/EditorContainer.test.tsx`:

```tsx
import { render, screen } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { EditorContainer } from './EditorContainer';
import { getFile } from '../../data';

describe('EditorContainer', () => {
  it('renders the open file lines through shared CodeLine components', () => {
    render(<EditorContainer file={getFile('app')!} />);
    expect(screen.getByText(/class AuthController/)).toBeInTheDocument();
  });
  it('shows the empty state when no file is open', () => {
    render(<EditorContainer file={null} />);
    expect(screen.getByText(/No file open/i)).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run test -- src/features/editor`
Expected: FAIL.

- [ ] **Step 3: Build the container**

Port the `Editor` component’s **state and orchestration** from `_design_src/lini/editor.jsx` into `EditorContainer` + a `useEditorState` hook: folds, breakpoints, caret/inline-edit, selection bar, hover, peek, collab cursors, scroll→breadcrumb/minimap, keyboard (⌘K inline edit, Esc, Tab). **All rendering delegates to the shared organisms from Task 1.9** (CodeLine, Minimap, Breadcrumb, SelectionBar, InlineEdit, PeekDef, CodeLens, GhostLine, CollabCursor, EditorEmpty). The container defines no presentational JSX beyond composing those. Timings/sizes from `src/constants`. Memoize `detectSymbols`/per-line highlight. `React.memo` the container. Standard transforms 1–8.

- [ ] **Step 4: Run to verify it passes**

Run: `npm run test -- src/features/editor && npm run typecheck && npm run lint`
Expected: PASS / 0 errors (lint confirms the container imports only `components`/`lib`/`data`/`constants`).

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat(editor): editor container composing shared organisms"
```

### Task 1.13: Wire slice end-to-end + E2E + fidelity

**Files:**
- Modify: `src/app/App.tsx` (mount `EditorContainer` with the open-file state)
- Create: `e2e/editor-slice.spec.ts`

- [ ] **Step 1: Write the failing E2E**

Create `e2e/editor-slice.spec.ts`:

```ts
import { test, expect } from '@playwright/test';

test('open a file from the explorer and see it in the editor', async ({ page }) => {
  await page.goto('/');
  await page.getByText('AuthController.php').first().click();
  await expect(page.getByText(/class AuthController/)).toBeVisible();
});

test('selecting a symbol shows the codelens spec affordance', async ({ page }) => {
  await page.goto('/');
  await page.getByText('AuthController.php').first().click();
  await expect(page.getByText(/spec/).first()).toBeVisible();
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npm run build && npm run e2e -- editor-slice`
Expected: FAIL (editor not yet wired to the open-file state) — if Task 1.11/1.12 already wired it, expect PASS and skip to Step 4.

- [ ] **Step 3: Wire the open-file state**

In `src/app/App.tsx` connect Explorer selection → `EditorContainer file={openFile}`. Confirm the activity bar’s Editor surface is the default.

- [ ] **Step 4: Run the full gate**

Run: `npm run typecheck && npm run lint && npm run coverage && npm run build && npm run e2e`
Expected: all pass; coverage ≥ thresholds on `lib/`, `components/`, `data/`.

- [ ] **Step 5: Fidelity check**

Open `_design_src/Lini IDE.html` and the built app side by side; confirm the Explorer + Editor surface match (fonts, colors, line gutter, CodeLens, minimap, selection bar, inline-edit). Note any deltas as follow-up issues.

- [ ] **Step 6: Commit**

```bash
git add -A && git commit -m "feat: wire editor vertical slice end-to-end with e2e coverage"
```

---

## Out of scope for this plan (future plans, one per phase)

- **Phase 2:** AI panel, Agent mission-control, Source-control/Diff, Specs, Search, Canvas.
- **Phase 3:** Database, Deploy.
- **Phase 4:** Spaces, Community, DevHub, Game, Music, Social, Onboarding, Tweaks panel UI, Extras, More×3, object-focus subsystem.
- **Phase 5:** performance pass (memo/virtualize/split verification), full-fidelity audit, polish.

Each will reuse the shared component library and follow the same hard rules (§8), TDD, and gates.
