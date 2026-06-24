# `lini-extension` WIT contract (placeholder)

This directory will hold the **frozen** `lini:ext@0.1.0` WIT world (`wit/lini.wit`) — the
component-model interface every extension links against. It is intentionally a placeholder until the
contract is authored and frozen in the dedicated workstream task (S6): freezing means a compatibility
test pins the world so it only ever evolves **additively** (see
[`docs/workflows/evolve-the-wit-contract.md`](../../../docs/workflows/evolve-the-wit-contract.md)).

Do not add a `wit/lini.wit` here ad hoc — it must land with its compat test in S6.
