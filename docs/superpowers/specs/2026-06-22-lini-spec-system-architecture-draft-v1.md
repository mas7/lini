# Lini Spec System Architecture - Draft v1

## 1. Purpose

This document defines a first draft for a native, spec-driven development system inside Lini.

The system should make specifications, implementation, tasks, tests, decisions, and history part of
one coherent workflow. The target experience is similar to "Git for specs":

- The current spec for a file or capability is easy for humans and LLMs to read.
- Historical spec changes explain how the current state came to exist.
- Every requirement can be traced to code, tests, decisions, tasks, and accepted changes.
- The IDE understands specs natively instead of treating them as ordinary Markdown.
- Code/spec drift can be detected mechanically.

The design goal is not to create a heavy process. The goal is to make intent, implementation, and
verification explicit enough that humans and agents can safely evolve a codebase over time.

## 2. Core Thesis

Markdown files are useful as an interface, but Markdown should not be the only source of truth.

The canonical model should be a structured spec graph:

```text
spec objects + accepted changes + trace graph = canonical truth
```

Readable specs are projections:

```text
canonical spec graph -> artifact sidecars, capability specs, IDE views, review summaries
```

This distinction matters because the project needs both of these properties:

- A human or LLM can quickly read the current intended behavior of a file.
- The system can deterministically answer why that behavior exists and which change introduced it.

Therefore:

- Humans and agents edit pending spec changes.
- Accepted changes update canonical spec objects.
- Sidecar `*.spec.md` files are materialized current views.
- Capability specs and product specs are also materialized views.
- The IDE reads the canonical graph and exposes native workflows.

## 3. Design Principles

### 3.1 Specs Are Operational State

Specs are not passive documentation. A spec object can block implementation, require tests, produce
diagnostics, and participate in review.

### 3.2 Current Specs Are Projections

The file beside implementation, such as `src/task/service.spec.md`, should be the current readable
view of the artifact. It should not be the only place where history lives.

The current sidecar answers:

- What does this file own?
- What requirements are currently active here?
- What decisions constrain this code?
- Which tests verify the behavior?
- Which pending or accepted changes touched this artifact?

The historical change records answer:

- Why was this behavior introduced?
- What alternatives were rejected?
- Which tasks implemented it?
- Which evidence proved it?
- How did the current spec evolve?

### 3.3 Anchors Beat Line Numbers

Line numbers are useful for display but too brittle for identity.

The system should anchor specs to code with layered identity:

- file path
- symbol path
- AST node kind
- last known line range
- content hash
- optional language-specific node hash

If code moves but the symbol remains identifiable, the IDE should remap the anchor. If the content
hash changes materially, the anchor should be marked as needing review.

### 3.4 Small Structured Metadata, Readable Markdown

Humans and LLMs should read Markdown. Tools should rely on stable structured metadata.

The system should prefer a hybrid model:

- Markdown for intent, reasoning, examples, and review.
- TOML or JSON for IDs, links, anchors, status, and deterministic projections.

### 3.5 Specs Are Scoped

Not every spec belongs at the same level. The system should support three levels:

- Product specs: what the product is and who it serves.
- Capability specs: behavior spanning multiple files or subsystems.
- Artifact specs: what one file, module, component, crate, or package owns.

Artifact sidecars should stay close to implementation. Cross-cutting behavior should live in
capability specs and link down to artifact specs.

### 3.6 Process Must Start Light

For an empty project, the system must work with one constitution and one change. It should not
require a large architecture upfront.

The process should scale from:

```text
one pending change -> one file -> one sidecar -> one test
```

to:

```text
many capabilities -> many artifacts -> trace graph -> drift diagnostics -> native IDE workflows
```

## 4. Proposed File Tree

For a mature project:

```text
project/
  AGENTS.md

  .lini/
    spec/
      manifest.toml
      schema/
        spec-v1.json

      objects/
        requirements/
        scenarios/
        decisions/
        tasks/
        anchors/
        evidence/
        changes/

      changes/
        0001-bootstrap/
          change.md
          requirements.md
          design.md
          tasks.md
          trace.toml

        0002-add-task-creation/
          change.md
          requirements.md
          design.md
          tasks.md
          trace.toml

      archive/
        0001-bootstrap/
          change.md
          requirements.md
          design.md
          tasks.md
          trace.toml

      projections/
        index.json
        artifact-map.json
        capability-map.json
        trace-graph.json
        stale-anchors.json

      templates/
        change.md
        requirements.md
        design.md
        tasks.md

  specs/
    product.spec.md
    capabilities/
      task-management.spec.md
      persistence.spec.md
    decisions/
      0001-storage-format.md

  src/
    task/
      model.ts
      model.spec.md
      service.ts
      service.spec.md
      storage.ts
      storage.spec.md

  tests/
    task/
      service.test.ts
      storage.test.ts
```

For an empty project, the starting tree can be much smaller:

```text
project/
  AGENTS.md
  README.md

  .lini/
    spec/
      manifest.toml
      changes/
        0001-bootstrap/
          change.md
          requirements.md
          design.md
          tasks.md
          trace.toml

  src/
```

After the first accepted implementation:

```text
project/
  .lini/
    spec/
      archive/
        0001-bootstrap/
          change.md
          requirements.md
          design.md
          tasks.md
          trace.toml

      objects/
        requirements/
        decisions/
        tasks/
        anchors/
        evidence/

      projections/
        index.json
        artifact-map.json
        trace-graph.json

  src/
    main.ts
    main.spec.md
```

## 5. Directory Responsibilities

### 5.1 `.lini/spec/`

Machine-governed spec state.

This directory stores canonical spec objects, active changes, archived changes, schemas, generated
indexes, and deterministic trace data. It is the equivalent of the spec system's internal database,
but stored in plain repository files.

### 5.2 `.lini/spec/manifest.toml`

Project-level spec system configuration.

Example:

```toml
schema_version = "spec-v1"
project_id = "example"

[governance]
require_artifact_sidecars = true
require_verification_for_requirements = true
block_stale_anchors_on_accept = true

[paths]
source = ["src"]
tests = ["tests"]
capability_specs = "specs/capabilities"
artifact_sidecars = "inline"
```

### 5.3 `.lini/spec/changes/`

Active proposed changes.

These are editable. They are the main place where humans and agents work before implementation is
accepted. A change folder captures:

- intent
- scope
- requirements
- examples
- design decisions
- implementation tasks
- trace links
- verification evidence

### 5.4 `.lini/spec/archive/`

Accepted historical changes.

Archived changes should be treated as immutable. If a later change revises behavior, it should add a
new change that supersedes or updates previous spec objects instead of rewriting history.

### 5.5 `.lini/spec/objects/`

Canonical accepted objects.

Objects should be small, addressable, and stable. They should include enough structured metadata to
support deterministic projection and validation.

Suggested object categories:

- `requirements/`
- `scenarios/`
- `decisions/`
- `tasks/`
- `anchors/`
- `evidence/`
- `changes/`

### 5.6 `.lini/spec/projections/`

Generated machine-readable views.

These files can be regenerated from canonical objects and accepted changes. They are useful for IDE
startup, CI checks, and LLM context selection.

Examples:

- `index.json`: all object IDs and metadata.
- `artifact-map.json`: file/symbol to spec object mappings.
- `capability-map.json`: capability to artifact/test mappings.
- `trace-graph.json`: normalized graph of requirements, decisions, tasks, anchors, and evidence.
- `stale-anchors.json`: anchors that need review.

### 5.7 `specs/`

Human-readable project-level and capability-level projections.

These files summarize current product and capability behavior. They should be readable without
opening every artifact sidecar.

### 5.8 `*.spec.md`

Artifact sidecar specs.

Each sidecar describes the current intended behavior and constraints of the adjacent implementation
artifact.

Example:

```text
src/task/service.ts
src/task/service.spec.md
```

Sidecars should be optimized for fast LLM and human comprehension.

## 6. Spec Object Model

The canonical graph is composed of object types. Each object needs:

- stable ID
- kind
- status
- owning change
- current text or data
- scope
- links to related objects
- optional supersession data

### 6.1 Requirement

A requirement describes an active expected behavior or constraint.

Example:

```toml
id = "REQ-task-create-valid-title"
kind = "requirement"
status = "active"
introduced_by = "CHG-0002-add-task-creation"
updated_by = ["CHG-0004-trim-title-before-validation"]

text = "A user can create a task with a non-empty title."

[scope]
product_area = "tasks"
capability = "task-management"
artifacts = ["src/task/service.ts"]

[links]
scenarios = ["SCN-task-create-valid-title"]
decisions = ["DEC-task-service-owns-validation"]
tasks = ["TASK-0002-03"]
anchors = ["ANC-task-service-createTask"]
evidence = ["EVD-task-service-create-valid-title-test"]
```

### 6.2 Scenario

A scenario gives a concrete example for a requirement.

Example:

```toml
id = "SCN-task-create-valid-title"
kind = "scenario"
status = "active"
requirement = "REQ-task-create-valid-title"

given = "There are no tasks."
when = "The user creates a task with title 'Buy milk'."
then = "One incomplete task titled 'Buy milk' exists."
```

Scenarios should be concrete enough to become acceptance tests.

### 6.3 Decision

A decision explains a technical or product choice.

Example:

```toml
id = "DEC-task-service-owns-validation"
kind = "decision"
status = "active"
introduced_by = "CHG-0002-add-task-creation"

decision = "Task title validation lives in the task service."
reason = "Storage should remain a persistence boundary and should not own business validation."

[links]
requirements = ["REQ-task-create-valid-title"]
artifacts = ["src/task/service.ts", "src/task/storage.ts"]
```

### 6.4 Task

A task describes an implementation step derived from a change.

Example:

```toml
id = "TASK-0002-03"
kind = "task"
status = "done"
change = "CHG-0002-add-task-creation"
text = "Implement createTask validation and persistence call."

[links]
requirements = ["REQ-task-create-valid-title"]
anchors = ["ANC-task-service-createTask"]
evidence = ["EVD-task-service-create-valid-title-test"]
```

### 6.5 Anchor

An anchor links spec objects to implementation or tests.

Example:

```toml
id = "ANC-task-service-createTask"
kind = "code_anchor"
status = "active"

[target]
file = "src/task/service.ts"
symbol = "createTask"
kind = "function"
line_range = [18, 52]
content_hash = "sha256:..."

[links]
requirements = ["REQ-task-create-valid-title"]
decisions = ["DEC-task-service-owns-validation"]
tasks = ["TASK-0002-03"]
```

### 6.6 Evidence

Evidence proves that some requirement, task, or decision has been verified.

Example:

```toml
id = "EVD-task-service-create-valid-title-test"
kind = "test_evidence"
status = "active"

[target]
file = "tests/task/service.test.ts"
symbol = "creates_task_with_valid_title"
command = "npm test -- tests/task/service.test.ts"

[links]
requirements = ["REQ-task-create-valid-title"]
tasks = ["TASK-0002-03"]
```

Evidence can include:

- unit tests
- integration tests
- property tests
- static checks
- manual verification records
- screenshots
- benchmark output
- security review notes

Manual evidence should be allowed but should be explicit and reviewable.

### 6.7 Change

A change represents a proposed or accepted spec delta.

Example:

```toml
id = "CHG-0002-add-task-creation"
kind = "change"
status = "accepted"
title = "Add task creation"
created_at = "2026-06-22T00:00:00Z"

[scope]
capabilities = ["task-management"]
artifacts = ["src/task/service.ts", "src/task/model.ts", "src/task/storage.ts"]

[links]
requirements = ["REQ-task-create-valid-title"]
decisions = ["DEC-task-service-owns-validation"]
tasks = ["TASK-0002-01", "TASK-0002-02", "TASK-0002-03"]
evidence = ["EVD-task-service-create-valid-title-test"]
```

## 7. Trace Graph

The trace graph is the normalized relationship model.

At minimum, it should support these edges:

```text
change -> requirement
change -> decision
change -> task
requirement -> scenario
requirement -> decision
requirement -> task
requirement -> anchor
requirement -> evidence
decision -> anchor
task -> anchor
task -> evidence
anchor -> artifact
evidence -> test
```

The trace graph should answer:

- Which requirements affect this file?
- Which code implements this requirement?
- Which tests verify this requirement?
- Which decisions constrain this symbol?
- Which accepted change introduced this behavior?
- Which pending change is touching this artifact?
- Which anchors are stale?
- Which requirements lack evidence?

## 8. Sidecar Spec Shape

Artifact sidecars should be concise and stable. They should give an LLM the current contract before
editing the adjacent file.

Example:

```md
# Spec: src/task/service.ts

## Purpose

Owns task creation and task state transitions.

## Public Behavior

### REQ-task-create-valid-title

A user can create a task with a non-empty title.

Introduced by: CHG-0002-add-task-creation
Updated by: CHG-0004-trim-title-before-validation
Implemented by: createTask
Verified by: creates_task_with_valid_title

### REQ-task-create-empty-title-rejected

A task title that is empty after trimming is rejected.

Introduced by: CHG-0004-trim-title-before-validation
Implemented by: createTask
Verified by: rejects_empty_task_title

## Decisions

### DEC-task-service-owns-validation

Validation lives in this service so storage remains a persistence boundary only.

## Invariants

- Task titles are trimmed before validation.
- Empty titles are rejected.
- New tasks start incomplete.
- Storage errors are returned to the caller; they are not swallowed.

## Trace

- Capability: task-management
- Active changes: none
- Anchors: ANC-task-service-createTask
```

Sidecars should avoid becoming historical essays. They should link to changes for history.

## 9. Change Folder Shape

Each pending change should have a predictable shape:

```text
.lini/spec/changes/0002-add-task-creation/
  change.md
  requirements.md
  design.md
  tasks.md
  trace.toml
```

### 9.1 `change.md`

Purpose:

- user intent
- problem statement
- scope
- non-goals
- affected capabilities
- acceptance summary

Example:

```md
# Change: Add Task Creation

## Intent

Users need to create tasks so they can record work to do.

## Scope

- Add task model.
- Add task creation behavior.
- Persist created tasks.

## Non-goals

- No due dates.
- No accounts.
- No sync.

## Acceptance Summary

- A valid title creates an incomplete task.
- An empty title is rejected.
- Created tasks persist across restart.
```

### 9.2 `requirements.md`

Purpose:

- requirements
- concrete scenarios
- edge cases
- acceptance criteria

Example:

```md
# Requirements

## REQ-task-create-valid-title

A user can create a task with a non-empty title.

### Scenario: create valid task

Given there are no tasks
When the user creates a task with title "Buy milk"
Then one incomplete task titled "Buy milk" exists

## REQ-task-create-empty-title-rejected

A task title that is empty after trimming is rejected.

### Scenario: reject blank task

Given there are no tasks
When the user creates a task with title "   "
Then creation fails with "title required"
And no task is saved
```

### 9.3 `design.md`

Purpose:

- technical approach
- boundaries
- alternatives considered
- decisions
- risks

Example:

```md
# Design

## DEC-task-service-owns-validation

Task title validation lives in the task service.

Reason: storage should stay a persistence boundary and should not own business rules.

## Alternatives

- Validate in storage: rejected because storage should not know product rules.
- Validate in UI only: rejected because CLI/API callers would bypass validation.
```

### 9.4 `tasks.md`

Purpose:

- small executable implementation steps
- task IDs
- expected evidence

Example:

```md
# Tasks

- [ ] TASK-0002-01 - Add task model.
- [ ] TASK-0002-02 - Add failing task creation tests.
- [ ] TASK-0002-03 - Implement createTask.
- [ ] TASK-0002-04 - Add persistence round-trip test.
- [ ] TASK-0002-05 - Regenerate sidecar specs and trace projections.
```

### 9.5 `trace.toml`

Purpose:

- structured links between pending objects
- proposed anchors
- required evidence

Example:

```toml
change = "CHG-0002-add-task-creation"

[[requirements]]
id = "REQ-task-create-valid-title"
artifacts = ["src/task/service.ts", "src/task/model.ts"]
tests = ["tests/task/service.test.ts#creates_task_with_valid_title"]

[[tasks]]
id = "TASK-0002-03"
requirements = ["REQ-task-create-valid-title", "REQ-task-create-empty-title-rejected"]
anchors = ["src/task/service.ts#createTask"]
```

## 10. Lifecycle

The lifecycle should feel like Git, but for spec state.

```text
init -> propose -> refine -> plan -> implement -> trace -> verify -> accept -> archive
```

### 10.1 Init

Create `.lini/spec/manifest.toml`, initial templates, and the first bootstrap change.

### 10.2 Propose

Create a pending change folder from user intent.

The proposed change is not implementation permission yet. It is a place to clarify behavior.

### 10.3 Refine

Turn intent into requirements, scenarios, edge cases, and non-goals.

The refine phase should answer:

- What user-visible behavior changes?
- What behavior is explicitly out of scope?
- What examples define correctness?
- What existing behavior must not regress?

### 10.4 Plan

Add design and tasks.

The plan should answer:

- Which artifacts are affected?
- Which boundaries are preserved?
- What tests will prove the change?
- What risks need review?

### 10.5 Implement

Implementation happens against task IDs and requirement IDs.

The agent or developer should read:

- project constitution
- active change files
- relevant capability specs
- relevant artifact sidecars

### 10.6 Trace

Attach changed code and tests to spec objects.

Trace can be proposed automatically by the IDE based on changed files and symbols, then confirmed by
the agent or human.

### 10.7 Verify

Run tests, static checks, projection checks, and drift checks.

Verification should fail if:

- accepted requirements lack evidence
- anchors cannot be resolved
- sidecars are stale
- changed behavior has no active change
- generated projections differ from committed projections

### 10.8 Accept

Accepting a change updates canonical objects and projections.

The accept operation should:

- validate pending change structure
- create or update canonical objects
- update trace graph
- regenerate sidecars
- regenerate capability specs when needed
- move the change into archive

### 10.9 Archive

Archived changes become history. They should not be rewritten during normal work.

If a past decision becomes wrong, create a new change that supersedes it.

## 11. Native IDE Integration

Lini should treat specs as a first-class service.

Suggested internal services:

```text
SpecStore
  Loads manifest, objects, active changes, archives, and projections.

SpecIndex
  Maps files, symbols, tests, requirements, decisions, tasks, and changes.

SpecProjection
  Materializes artifact sidecars, capability specs, and machine projections.

SpecDiagnostics
  Reports stale anchors, missing evidence, missing sidecars, and code/spec drift.

SpecWorkbench
  Provides native panels, commands, gutters, blame, trace views, and task execution.
```

### 11.1 Editor Features

The editor should expose spec context near code:

- Gutter badges for linked requirements, decisions, and tasks.
- Hover on a symbol to show active requirements and decisions.
- Command: show spec for current symbol.
- Command: show history for current symbol.
- Command: attach current selection to requirement.
- Inline diagnostic for stale anchors.
- Inline diagnostic for changed code without active spec change.

### 11.2 Workbench Features

The workbench should expose spec workflows:

- Spec status panel.
- Active changes panel.
- Requirement-to-code trace graph.
- Code diff beside spec delta.
- Task checklist linked to implementation files.
- Verification status per requirement.
- Archive/history browser.

### 11.3 Agent Features

Agents should use the spec graph for context selection:

- Before editing a file, read the artifact sidecar.
- Before implementing a task, read linked requirements and decisions.
- Before accepting a change, verify trace completeness.
- When code changes, propose trace updates.
- When a spec changes, propose affected tests and artifacts.

## 12. Commands

The command set should mirror the lifecycle.

```text
lini spec init
lini spec status
lini spec propose <title>
lini spec refine <change-id>
lini spec plan <change-id>
lini spec trace <change-id>
lini spec verify <change-id>
lini spec accept <change-id>
lini spec archive <change-id>
lini spec project
lini spec doctor
```

### 12.1 `spec status`

Shows:

- active changes
- changed implementation files
- stale anchors
- missing evidence
- stale projections
- sidecars needing regeneration

### 12.2 `spec project`

Regenerates:

- sidecar specs
- capability specs
- index files
- trace graph

### 12.3 `spec doctor`

Finds structural problems:

- duplicate IDs
- broken links
- missing objects
- orphan sidecars
- anchors pointing to missing files
- requirements without verification

## 13. Governance Rules

The system should support mechanical enforcement.

Initial rules:

- Every governed source file has an artifact spec or explicit exemption.
- Every accepted requirement has at least one evidence link unless marked exploratory.
- Every accepted task links to code, test, docs, or explicit non-code evidence.
- Every accepted sidecar is reproducible from canonical spec objects.
- Every code anchor resolves or is marked stale.
- Stale anchors block change acceptance unless explicitly waived.
- Public behavior changes require an active change.
- Capability specs must link to at least one requirement.
- Requirement IDs, decision IDs, task IDs, anchor IDs, and evidence IDs are globally unique.

For empty projects, enforcement can start with a smaller set:

- Active change exists before implementation.
- Accepted requirements have scenarios.
- Accepted sidecars regenerate cleanly.
- Broken links fail verification.

## 14. Drift Model

Drift is any mismatch between the canonical spec graph, generated projections, and implementation.

Types of drift:

### 14.1 Projection Drift

Generated sidecars or index files differ from committed files.

Fix:

```text
lini spec project
```

### 14.2 Anchor Drift

An anchor points to a missing file, missing symbol, or changed content hash.

Fix:

- remap the anchor
- confirm the changed code still satisfies linked requirements
- update evidence if behavior changed

### 14.3 Behavior Drift

Code changes alter behavior without an active spec change.

Fix:

- create a spec change
- link the code change to an existing active change
- or revert the behavior change

### 14.4 Evidence Drift

A requirement has no passing verification evidence.

Fix:

- add tests
- update evidence links
- mark requirement exploratory with explicit expiry

## 15. Versioning

The spec system should version schemas and objects separately.

Suggested fields:

```toml
schema_version = "spec-v1"
object_version = 1
```

Object changes should preserve history:

- New behavior creates new requirement IDs.
- Revised behavior updates existing requirement IDs through a new accepted change.
- Removed behavior marks requirements as retired.
- Superseded decisions remain in history and point to the replacement decision.

Statuses:

```text
draft
active
accepted
retired
superseded
stale
waived
```

## 16. Handling Deletion and Refactors

Refactors should not automatically retire requirements.

When code moves:

- anchors should remap if the symbol identity remains clear
- sidecars should move or regenerate beside the new artifact
- trace links should preserve requirement history

When behavior is removed:

- create a change that retires the requirement
- update capability specs
- update tests and evidence
- archive the removal rationale

When a file is deleted:

- all anchors to that file become stale
- requirements must be remapped, retired, or moved to another artifact
- acceptance is blocked until stale anchors are resolved

## 17. Empty Project Workflow

For an empty project, start with the smallest useful loop.

Initial tree:

```text
project/
  AGENTS.md
  README.md
  .lini/
    spec/
      manifest.toml
      changes/
        0001-bootstrap/
          change.md
          requirements.md
          design.md
          tasks.md
          trace.toml
  src/
```

Bootstrap flow:

1. Write the project constitution.
2. Create `0001-bootstrap`.
3. Define the smallest product behavior.
4. Write scenarios.
5. Write tasks.
6. Implement only those tasks.
7. Add tests as evidence.
8. Generate sidecars.
9. Accept and archive the change.

The first sidecar should appear only once implementation exists:

```text
src/main.ts
src/main.spec.md
```

## 18. Relationship To AGENTS.md

`AGENTS.md` remains the contributor and agent law.

The spec system should not replace it. Instead:

- `AGENTS.md` defines rules for working in the repo.
- `.lini/spec/manifest.toml` configures the spec engine.
- `.lini/spec/changes/` defines pending behavior changes.
- sidecars define current artifact contracts.

Before editing a source file, an agent should read:

1. `AGENTS.md`
2. relevant package/crate/module instructions
3. active change files
4. relevant capability specs
5. adjacent artifact sidecar

## 19. Open Design Questions

The following need deeper design before implementation:

- Should canonical objects be one TOML file per object, or grouped by change?
- Which projections should be committed versus generated only locally?
- How strict should sidecar reproducibility be during early development?
- How should non-code artifacts, such as design files or screenshots, be anchored?
- Should manual verification evidence expire?
- How should spec changes be reviewed in pull requests?
- What is the minimum useful anchor model per language?
- Should the CLI live inside Lini, xtask, or a separate `lini-spec` crate?
- How should conflicts between concurrent spec changes be resolved?

## 20. Implementation Direction

A conservative phased implementation would be:

### Phase 1 - File Format And Manual Workflow

- Define manifest.
- Define change folder structure.
- Define object schema.
- Write manual sidecars.
- Add `spec status` and `spec doctor` over files and links.

### Phase 2 - Projection Engine

- Convert accepted changes into canonical objects.
- Generate sidecar specs.
- Generate trace graph.
- Check projection drift.

### Phase 3 - Anchors

- Add file/symbol anchors.
- Add content hashes.
- Detect stale anchors.
- Support remapping.

### Phase 4 - IDE Integration

- Add spec side panel.
- Add gutter badges.
- Add hover context.
- Add active change status.

### Phase 5 - Agent Workflow

- Use spec graph for context gathering.
- Auto-propose trace links from changed code.
- Block acceptance on missing evidence or stale anchors.
- Generate review summaries from trace graph.

## 21. Summary

The refined architecture is:

```text
Pending changes are edited.
Accepted changes update canonical objects.
Canonical objects form a trace graph.
Sidecar specs are generated current views.
The IDE understands the graph natively.
Verification prevents drift.
```

The essential principle:

```text
Markdown is the interface.
The spec graph is the truth.
The IDE is the workflow.
```
