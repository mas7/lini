; Augmented TypeScript tags query (vendored for lini-syntax, Phase 5 Task 5).
;
; tree-sitter-typescript's upstream `queries/tags.scm` only tags *signatures* and
; *abstract* declarations (`function_signature`, `method_signature`,
; `abstract_class_declaration`, `interface_declaration`, `module`) — it does NOT tag
; concrete `class_declaration` / `function_declaration` / arrow-function `lexical_declaration`
; bodies. Quick-Open over an ordinary `.ts`/`.tsx` file therefore returned `[]`.
;
; This vendored query keeps every upstream `@definition.*` rule verbatim and ADDS the
; concrete rules that tree-sitter-javascript's tags query already carries, adapted to the
; TypeScript grammar's own node/field names (verified against tree-sitter-typescript 0.23.2:
; `class_declaration` name → `type_identifier`, `function_declaration` name → `identifier`,
; `method_definition` name → `property_identifier`, `variable_declarator` name → `identifier`,
; value → `arrow_function`/`function_expression`). Compiles against both `LANGUAGE_TYPESCRIPT`
; and `LANGUAGE_TSX` (the TSX grammar is a superset). The `@reference.*` rules are dropped —
; `symbols()` collects definitions only.

; ── upstream TypeScript definition rules (preserved verbatim) ────────────────

(function_signature
  name: (identifier) @name) @definition.function

(method_signature
  name: (property_identifier) @name) @definition.method

(abstract_method_signature
  name: (property_identifier) @name) @definition.method

(abstract_class_declaration
  name: (type_identifier) @name) @definition.class

(module
  name: (identifier) @name) @definition.module

(interface_declaration
  name: (type_identifier) @name) @definition.interface

; ── concrete declarations (adapted from tree-sitter-javascript's tags query) ──

(class_declaration
  name: (type_identifier) @name) @definition.class

(function_declaration
  name: (identifier) @name) @definition.function

(generator_function_declaration
  name: (identifier) @name) @definition.function

(method_definition
  name: (property_identifier) @name) @definition.method

; top-level `const f = () => {}` / `const f = function () {}`
(lexical_declaration
  (variable_declarator
    name: (identifier) @name
    value: [(arrow_function) (function_expression)]) @definition.function)

(variable_declaration
  (variable_declarator
    name: (identifier) @name
    value: [(arrow_function) (function_expression)]) @definition.function)
