# Contributing

## Build And Test

Use the repository `Makefile`:

```sh
make
```

That runs formatting checks, unit tests, the E2E suite, and clippy.

## Code Style

- Prefer simple, maintainable, idiomatic Rust over extra feature coverage that
  would add disproportionate complexity.
- Avoid speculative abstractions.
- Prefer explicit error handling over panics in production paths. Use concrete
  error types at internal domain boundaries where callers branch on error kind.
  `Result<_, String>` can be used at display boundaries where callers never
  inspect the error variant (e.g. CLI entry points and trait methods that
  terminate in user-facing output).
- Add dependencies incrementally, only when the implementation needs them.
- Only valid IR that a production compiler could emit is in scope; LLVM's
  verifier rejects invalid input before lowering. Do not add checks, error
  paths, or tests for IR rejected by the textual parser,
  `opt -passes=verify -disable-output`, or an assertions-enabled LLVM (including
  bitcode accepted only because the release bitcode reader skips checks such as
  inline asm constraints), or for failures that need `--no-verify`. Reproducers
  must pass `opt -passes=verify -disable-output` (after `llvm-dis` for bitcode).

## Tests

Unit tests live alongside the source in `src/` and run via `cargo test`.

End-to-end tests live under `tests/<category>/` as standalone `.c`, `.cc`,
`.ll`, or `.rs` files. Each test embeds TOML metadata between comment markers:

```c
// ---
// description = "Integer addition lowers and verifies"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// ---
```

`tests/run.py` discovers these files, compiles them, translates via
llvm2cprover, runs CBMC, and checks the outcome against `expected`. Output is
TAP. Run with `make test-e2e`. Outputs (`*.goto`) are written next to each
test; `--tmpdir DIR` mirrors them under `DIR` instead, e.g. for a read-only
checkout.

`make test-e2e-goto-convert` translates with `--goto-convert` and additionally
requires CBMC's per-property results to match those of CBMC's own conversion.
`make test-e2e-esbmc` verifies with ESBMC instead; `esbmc_skip = "reason"`
skips a test there, and contract-enforcement tests are skipped automatically.

### Fuzzing (Optional)

`tests/fuzz/csmith.py` differentially fuzzes the translator with
[Csmith](https://github.com/csmith-project/csmith): the native `-O0` checksum
is the oracle; the same program must verify under `clang → llvm2cprover → cbmc`.
It is not part of `make` and is not required for ordinary changes; run it
deliberately (e.g. before a release or after touching instruction lowering).
It needs `csmith`, `clang`, and `cbmc` on `PATH` plus a built
`target/debug/llvm2cprover`:

```sh
tests/fuzz/csmith.py run --out /tmp/fuzz --seeds 1-500 -j 16   # exit 1 iff actionable
tests/fuzz/csmith.py run --cpp --out /tmp/fuzz-cpp --seeds 1-500 -j 16   # C++ via clang++
tests/fuzz/csmith.py run --virt aarch64 --out /tmp/fuzz-aarch64 --seeds 1-500 -j 16  # cross + qemu
tests/fuzz/csmith.py reduce --out /tmp/fuzz --seed 18           # creduce a failing seed
```

Failing seeds keep their artifacts under `<out>/seed-N/`; every outcome is
appended to `<out>/results.jsonl`.

## Documentation

- Keep public rustdoc minimal and useful.
- Add executable rustdoc examples for public APIs where a short example clarifies
  intended use or important semantics.
- Add short rationale comments on non-trivial code paths when future readers
  would otherwise have to reconstruct the invariant or semantic constraint from
  scratch.
- Prefer code-adjacent documentation and module docs over long external design
  prose when they disagree.
