---
name: clay-design-language
description: Change Clay's Rhai design language (a new shape, lattice, transform or other script function) and keep the prelude, the agent-facing guide, the MCP server and the tests in step. Use when adding or changing anything a design script can call.
---

# Changing the design language

Designs are Rhai scripts over Fidget fields: millimetres, Z up, and the last expression is
the part. What a script can call comes from three places, and agents learn it from one.

| Where | What lives there |
| --- | --- |
| Fidget's Rhai bindings | `sphere`, `box`, `circle`, `rectangle`, `union`, `intersection`, `difference`, `blend`, `move`, `rotate_*`, `extrude_z`, `remap`, … |
| `crates/clay-core/src/prelude.rhai` | Clay's own functions written in Rhai: `cylinder`, `hole`, `cuboid`, lattices, `infill`, `shell`, `scale`, … A prelude function replaces a Fidget one of the same name (as `scale` does) |
| `crates/clay-core/src/design.rs` | functions that need Rust: `feature()` and anything else that records data or needs more than field arithmetic |
| `crates/clay-core/src/guide.md` | **what agents are told**, through the MCP `guide` tool |

## Steps

1. **Prefer the prelude.** If the function is field arithmetic, write it in
   `prelude.rhai` with a `///` comment giving units and argument meanings. Use Rust in
   `design.rs` only when Rhai can't do it.
2. **Keep naming explicit-ready.** Name things the way they will be named once they become
   exact B-rep with Open CASCADE (holes, faces and features are named with `feature()`).
   Don't add anything that depends on the result being a mesh.
3. **Document it in `guide.md`.** Add it to the right table, with units and any accuracy
   caveat that measuring would reveal (like the gyroid's ±13% wall). Keep the guide short,
   because agents read all of it. Use an example that is not any task: a test fails if a
   line of a reference solution appears in the guide.
4. **Probe it for traps.** Look for ways it builds without complaint but isn't what the
   script appears to ask for: a field that isn't a distance (so `shell`, `offset` and
   `infill` come out the wrong thickness), a parameter range that quietly goes solid, empty
   or flat, and conventions that clash with neighbouring functions. Write small probe
   scripts and measure them with `clay-check`. Fix the silent ones: make them correct, or
   make them fail with an error that says what to change. Add what you found to
   `docs/research/design-language-traps.md`.
5. **Test it.** Add a unit test in `clay-core` that builds and measures a script using it.
   If it changes what a tool reports, extend `crates/clay-mcp/tests/stdio.rs`.
6. **Check the tasks still mean what they say.** Run `cargo test --release`. A new
   function can make a `wrong/` design pass or a task trivial. If it does, update the task
   (see the `clay-new-task` skill).

## Measuring and tolerance

`measure` and `clay-check` share `clay_core::WALL_TOLERANCE` (0.02 mm), and `clay-check`
measures at a quarter of a task's minimum wall, as the guide advises. If you change either
one, change both, or the two will report different results and agents will "fix" walls
that already pass.
