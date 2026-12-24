# llvm2cprover

`llvm2cprover` translates supported [LLVM](https://llvm.org/) bitcode and
textual LLVM IR into [CBMC](https://www.cprover.org/cbmc/) GOTO binaries. This
lets LLVM-emitting languages use CBMC as a bounded model checking backend.
Unsupported LLVM features produce translation errors; a small set of
intentionally unsound fallbacks is available as an opt-in.

## Quick start

### Prerequisites

- **LLVM 23 or later**
- **Rust stable** and Cargo
- **CBMC**
- *Development dependencies:*
    - **Clang**
    - **Python 3**

Build the release binary from a checkout:

```sh
git submodule update --init
make release
```

The binary is written to `target/release/llvm2cprover`. Either invoke it there
or place it in your `PATH`; commands after the quick start assume the latter.

Create a small verification target:

```c
/* example.c */
extern void __CPROVER_assert(_Bool, const char *);

int add(int lhs, int rhs) {
    return lhs + rhs;
}

int main(void) {
    __CPROVER_assert(add(2, 3) == 5, "addition");
    return 0;
}
```

Compile, translate, and verify it:

```sh
clang -emit-llvm -c -O0 example.c -o example.bc
./target/release/llvm2cprover example.bc -o example.goto
cbmc example.goto --function main
```

CBMC is a bounded model checker. For programs with loops or recursion, choose
appropriate unwind bounds and review CBMC's unwinding results as part of the
verification claim.

## Translation

The input may be LLVM bitcode, textual LLVM IR, or standard input. The default
output is the input path with its extension replaced by `.goto`; standard input
defaults to `a.goto`.

```sh
# Bitcode
llvm2cprover input.bc -o input.goto

# Textual LLVM IR
llvm2cprover --input-format ll input.ll -o input.goto

# Bitcode from standard input
clang -emit-llvm -c -O0 foo.c -o - \
  | llvm2cprover - -o foo.goto
```

`--input-format auto|bc|ll` overrides input detection when necessary. Repeat
`--entry <function>` to restrict lowered function bodies, globals, and manifest
contracts to the cone of influence of the selected entry points. Run
`llvm2cprover --help` for the complete command-line reference.

### Machine model

`--machine-model auto` infers the machine model from the LLVM data layout and
target triple. Use `--machine-model ilp32|lp64|llp64` to override it
explicitly. The resolved model and raw LLVM target information are included in
translation reports.

### Symbol renaming

`--rename-prefix <prefix>` prefixes module-level function and global
definitions, together with all references to them. This is useful when
independently translated program variants must coexist:

```sh
llvm2cprover --rename-prefix old_ old.bc -o old.goto
cbmc old.goto --function old_main
```

External declarations, LLVM intrinsics, `__CPROVER_*` builtins, llvm2cprover
runtime symbols, and struct type tags remain shared. Renamed definitions of C
runtime functions stay ordinary functions, so intrinsics such as `llvm.memcpy`
no longer call them (see [Semantics](#semantics)). Contract manifests keep naming
the original LLVM symbols, so one manifest serves every variant; `--entry`,
`--replace-with-contract` and `--enforce-contract` name the prefixed symbols.
A manifest name that is not an original symbol is used as written, so a
manifest may also name the prefixed symbols of one specific variant.

### Input verification

LLVM's verifier runs before passes and lowering; invalid IR fails translation.
The hidden `--no-verify` skips it, but invalid IR is unsupported and may crash,
fail, or translate wrongly.

### LLVM pre-passes

`--pre-passes <pipeline>` runs an LLVM pass pipeline, in `opt -passes=` syntax,
on the verified module before anything else, using the LLVM llvm2cprover links
against.

This can help where unoptimized IR defeats CBMC's constant propagation, e.g. a
stack temporary larger than `--max-field-sensitivity-array-size` that is copied
into an object (`sroa` removes the temporary):

```sh
llvm2cprover --pre-passes sroa input.bc -o input.goto
```

The optimized module is what gets verified. Passes may remove undefined
behavior that verification would otherwise report (SROA drops out-of-bounds
constant-offset accesses to stack slots) or refine `undef`; keep pipelines
small. An invalid pipeline is an error; `--report` records the pipeline.

### Emitting LLVM IR

`--emit-llvm` writes the module after llvm2cprover's LLVM IR transformations
(`--pre-passes`, then `--rename-prefix`) as bitcode to the required `-o` instead of
lowering it to GOTO, like other LLVM tools. GOTO-only options (`--entry`,
`--contracts`, `--report`, ...) are rejected with it:

```sh
llvm2cprover --rename-prefix c_ --emit-llvm c.bc -o c_prefixed.bc
```

### Indirect-call groups

By default, CBMC resolves an indirect call to every address-taken function with
a compatible type. This can result in formula blow-up whenever symex cannot
fold the pointer, e.g. when multiple equivalent implementations are linked for
equivalence checking. `--fp-groups FILE` (requires `--entry`)
has llvm2cprover emit the dispatch instead:

```toml
[groups]
c = ["c_apply", "c_hash"]
rust = ["rust_apply", "rust_hash"]
```

Each indirect `call` or `invoke` tries the address-taken functions in the cone
whose LLVM function type matches exactly, restricted to the caller's group plus
ungrouped functions; an ungrouped caller sees all of them. Any other target
fails an assertion and ends the path. Candidates keep their replacement or
plain `model`; candidates with `requires`/`ensures` contracts are rejected.
Group members are module function names after `--rename-prefix`, and a name
that is not a function in the module is an error.

### ESBMC and goto-conversion

By default the `.goto` file holds structured function bodies in its symbol
table, which CBMC (and `goto-cc`) goto-convert on load. `--goto-convert` also
emits the converted instruction lists, which other consumers require; CBMC
then uses them as they are. `--esbmc` implies `--goto-convert` for
[ESBMC](https://github.com/esbmc/esbmc) (8.x or later reads CBMC binaries).
`--esbmc` rejects:

- `--enforce-contract`: frame checking needs CBMC's DFCC pass.
- `llvm.global_ctors`, `.preinit_array`, and `.init_array`: ESBMC ignores CBMC
  constructor functions.
- Definitions of C runtime functions ESBMC models by name, such as `memmove`:
  ESBMC would replace them.
- CBMC's MMIO hooks: ESBMC has no MMIO pass.

Pass `--function` explicitly to ESBMC:

```sh
llvm2cprover --esbmc example.bc -o example.goto
esbmc --binary example.goto --function main
```

## Semantics

llvm2cprover verifies the LLVM module, not its source. The GOTO program follows
the [LLVM Language Reference](https://llvm.org/docs/LangRef.html) for the
module's target and data layout; where CBMC's C frontend reads the same source
differently, LLVM semantics win.

A module's definition of a C runtime function replaces the model CBMC or
llvm2cprover would use, as linking it would, and must keep the model's
signature. Calls then run the definition: this covers `__assert_fail`, the
`__cxa_*` exception hooks, `malloc` for `__cxa_allocate_exception`, and
`memcpy`, `memmove`, or `memset` for the matching intrinsic (`llvm.memcpy`
falls back to `memmove`; a contract on the definition fails closed there).
Other intrinsics that would lower to a defined model, such as `llvm.sqrt` with
a defined `sqrt`, fail closed. Because CBMC models `abort()` as `assume(0)`, a
linked libc `__assert_fail` that ends in `abort()` fails no property.

Rust core panic entry points stay failures even when defined, and defining a
name that starts with `llvm.`, `__CPROVER_`, or `__llvm2cprover_` fails closed,
except CBMC's MMIO models `__CPROVER_mm_io_r` and `__CPROVER_mm_io_w`, which
CBMC calls before each dereference.

Undefined behavior follows LLVM's split:

- Immediate undefined behavior fails a property: CBMC's standard checks catch
  invalid memory accesses and division by zero or overflow; `unreachable`,
  `llvm.trap`, and `llvm.ubsantrap` lower to failing assertions.
- `poison` and `undef` are fresh nondet values, and `freeze` is the identity.
  LLVM permits every explored execution, but undefined behavior triggered only
  by `poison` (such as branching on it) goes unreported. `undef` and `poison`
  global initializers lower to zero, matching LLVM codegen. A violated `nsw`,
  `nuw`, `exact`, `disjoint`, `nneg`, or `samesign` flag makes the result
  `poison`; `--strict=poison-flags` and `--unsound=poison-flags` change that
  (see [Soundness and limitations](#soundness-and-limitations)).
  `icmp samesign` on pointers fails closed.
- Attributes and metadata (`noalias`, `nonnull`, `align`, `!range`, ...) are
  ignored, so the undefined behavior or `poison` they imply goes unreported.

Atomic accesses lose their memory ordering (atomic loads and stores lower to
plain accesses), `fence` lowers to a no-op, and llvm2cprover adds no data-race
checks. The checker's memory model decides which interleavings to explore, so
under sequential consistency (the default in CBMC and ESBMC) behaviors LLVM
allows for non-`seq_cst` atomics go unexplored.

C++ exceptions use one in-flight exception record per thread. `__cxa_throw`
and `resume` raise it. While it is in flight, a call that may unwind returns
from its caller, and an `invoke` branches to its landing pad. Landing pads take
only catch-all and cleanup clauses. A landing pad takes the exception out of
flight, and `__cxa_end_catch` clears the record. `__cxa_rethrow` raises the
caught exception again; it fails an assertion if a nested handler already
ended it. Unwinding out of a `nounwind` function or through a `nounwind` call
fails a property, except in modules without EH constructs, so an exception from
another linked translation unit unwinding there goes unchecked. Undefined
functions, including other EH runtime entry points such as
`std::rethrow_exception`, never raise.

Known divergences from CBMC on C sources:

- Signed overflow outside division, out-of-range shifts, and out-of-range
  float-to-integer conversions produce `poison` rather than failing a check
  (Clang lowers them to `nsw` arithmetic, shift instructions, and
  `fptosi`/`fptoui`). Compile with
  `-fsanitize=signed-integer-overflow,shift,float-cast-overflow
  -fsanitize-trap=all` to check them.
- Fixed-size block-scoped locals stay live until function return: Clang
  allocates them in the entry block, and llvm2cprover drops `llvm.lifetime.end`.
  `llvm.lifetime.start` makes the local's contents nondeterministic again.
- Integer widths, layout, and byte order come from the data layout; CBMC's
  `--16`, `--32`, and `--big-endian` do not apply. Compile for the target
  instead.

To check these semantics, differential fuzzing compares CBMC on Csmith-generated
programs against native execution (see
[CONTRIBUTING.md](CONTRIBUTING.md#fuzzing-optional)). Csmith generates defined
programs, so fuzzing covers defined behavior; the test suite covers the checks.

## Soundness and limitations

Translation fails when llvm2cprover cannot preserve the semantics of an LLVM
construct. In particular:

- Unmatched stateful inline assembly always fails closed; exact manifest
  mappings can route it to compiled model functions.
- Module-level inline assembly fails closed, even with `--entry`: it may run
  code outside any call path (e.g. from `.init_array`).
- `llvm.global_dtors` and ELF `.fini_array` entries fail closed: they run
  after the entry returns (`llvm.global_ctors`, `.preinit_array`, and
  `.init_array` run before it, in ELF link order); `.init_array` globals used
  by code, other suffixes, `.ctors`/`.dtors`, `.init`/`.fini`, and Mach-O and
  COFF initializer sections also fail closed.
- Unsupported LLVM intrinsics fail closed; a manifest `model` can stand in.
- `llvm.load.relative` fails closed. For PIC and PIE targets (the default for
  clang on Linux and for rustc), LLVM's `-O2` pipeline turns constant tables of
  pointers, such as a `switch` returning string literals, into relative lookup
  tables read with it. Build with `-fno-pic -fno-pie` (Rust:
  `-C relocation-model=static`) to keep plain tables of pointers.
- `extern_weak` globals and functions fail closed unless `--entry` prunes
  them: an unresolved one is null, but CBMC gives every symbol a non-null
  address.
- Fast-math flags fail closed: they make some results poison (`nnan`, `ninf`)
  or allow results other than the IEEE one.
- Memory types that lower to a different size than LLVM gives them fail
  closed: `<N x i1>` (one byte per lane instead of one bit) in memory, alone or
  in a struct, and odd-width integers such as `i24` as array elements, counted
  or dynamic `alloca`s, or `getelementptr` source types (packed instead of
  LLVM's padded stride); a single such object may be smaller than LLVM's, so an
  access to its padding is a false alarm.
- An untracked `stackrestore` fails closed, as does a dynamic `alloca` in a
  loop that no `stacksave` before it in its block restores on every iteration.
- Non-assembly `callbr`, unwind-capable inline assembly, and overlapping
  inline-assembly mappings fail closed.
- Contract replacement rejects address-taken targets, indirect uses, and
  `invoke` call sites.
- Contract enforcement rejects recursive, variadic, external, indirectly used,
  and `invoke`-called targets.
- Contract enforcement currently rejects input uses or definitions of `free`.
- Void enforcement targets currently require `assigns = []`.
- CBMC builtins that CBMC's C frontend turns into expressions fail closed,
  except `__CPROVER_same_object`, `r_ok`, `w_ok`, `rw_ok`, `OBJECT_SIZE`,
  `POINTER_OBJECT`, `POINTER_OFFSET`, `DYNAMIC_OBJECT`, and the `f` and `d`
  forms of `isnan`, `isinf`, and `isfinite`.

Unsound approximations are opt-in by feature:

- `--unsound=varargs` ignores `va_start`, `va_end`, and `va_copy`.
- `--unsound=module-asm` ignores module-level inline assembly.
- `--unsound=global-dtors` ignores `llvm.global_dtors` and `.fini_array`.
- `--unsound=extern-weak` assumes `extern_weak` symbols are linked.
- `--unsound=fast-math` ignores fast-math flags and verifies the IEEE result.
- `--unsound=poison-flags` ignores every poison-generating flag, including
  `nsw`/`nuw` on arithmetic, and uses the plain result, which LLVM need not
  preserve for a violated flag (reported once per function in which one could
  yield `poison`).

Bare `--unsound` enables all available approximations and prints a warning;
automation should use explicit selectors. Every approximation actually taken is
included in `--report` output.

Stricter-than-LLVM checks are opt-in by feature as well; they may raise false
alarms but never hide undefined behavior, so `--report` does not list them.
`--strict=poison-flags` computes the plain result and asserts `exact`,
`disjoint`, `nneg`, `trunc nuw`/`nsw`, and `samesign` (property class
`poison`), leaving `nsw`/`nuw` on `add`, `sub`, `mul`, and `shl` as `poison`.
That is stricter than LLVM, where a violated flag is undefined behavior only
once its `poison` is used (a speculated instruction discarded by a `select` is
defined), but it avoids free nondet values that slow down the solver, e.g. as
memory indices. It contradicts `--unsound=poison-flags`, so the two are
rejected together.

## Contracts

Contracts keep their logic in ordinary compiled helper functions. TOML
manifests map those helper symbols to target functions; they do not define
another expression language. Pass one or more manifests by repeating
`--contracts <file.toml>`.

There are three ways a function contract participates in verification:

| Workflow | `requires` | Function behavior | `ensures` | Writable frame |
| --- | --- | --- | --- | --- |
| Ordinary call | assume | real body, or trusted `model` | assert | attach metadata |
| Replacement | assert | havoc frame and result | assume | havoc returned objects |
| Enforcement | assume | preserved real body | assert | check with CBMC DFCC |

Replacement is a caller-side abstraction. Enforcement is a separate proof
obligation that checks the abstraction against the preserved implementation. A
trusted `model` is not discharged by either mechanism.

Ordinary instrumentation assumes `requires`, so a violating call ends the
caller's path silently. It instruments direct calls only, so an indirect call
runs the target without `requires` and `ensures`. Replacement checks callers;
replacement, enforcement, and `--fp-groups` reject indirectly called targets.

### Complete example

The following contract says that `increment` writes only `counter`, increments
it by one, and returns the new value:

```c
/* increment.c */
extern void __CPROVER_assert(_Bool, const char *);

int counter;

int increment(void) {
    return ++counter;
}

_Bool requires_increment(void) {
    return counter < 100;
}

int snapshot_increment(void) {
    return counter;
}

int *assigns_increment(void) {
    return &counter;
}

_Bool ensures_increment(int before, int result) {
    return counter == before + 1 && result == counter;
}

int main(void) {
    counter = 41;
    int result = increment();
    __CPROVER_assert(counter == 42, "post-state");
    __CPROVER_assert(result == 42, "result");
    return 0;
}
```

```toml
# increment.toml
[functions.increment]
requires = "requires_increment"
snapshot = "snapshot_increment"
ensures = "ensures_increment"
assigns = ["assigns_increment"]
```

Compile the target and helpers into the same LLVM module:

```sh
clang -emit-llvm -c -O0 increment.c -o increment.bc
```

Ordinary instrumentation assumes the precondition before a real call and
asserts the postcondition afterward:

```sh
llvm2cprover increment.bc --contracts increment.toml -o increment.goto
cbmc increment.goto --function main
```

### Helper conventions

Helpers receive the target's fixed parameters in their original order:

- `requires(parameters...) -> value`
- `snapshot(parameters...) -> non-void value`
- `ensures(parameters..., snapshot?, result?) -> value`
- `model(parameters...) -> target return type`
- each `assigns(parameters...) -> pointer to one writable object`

The snapshot is captured after `requires` and before the target, model, or
replacement frame havoc. When present, it is passed to `ensures` after the
target parameters and before the non-void target result. A `snapshot` without
`ensures` is rejected, because the captured value would have no consumer.

Every nonempty `assigns` helper must be a compiled, observationally read-only
definition returning a pointer to one concrete, nonlocal writable object. Use
multiple helpers for multiple objects and `assigns = []` for an explicitly pure
function. Translation rejects nonlocal helper stores, volatile or atomic
accesses, fences, memory-writing intrinsics, potentially side-effecting calls,
and returned pointers that may point into the helper's own stack frame,
including through local spill slots, `select`, `phi`, or `inttoptr`.

LLVM pointers are opaque, and Clang addresses fields and array elements with
byte (`i8`) GEPs, so the IR rarely conveys the size of the object an assigns
helper returns. Declare, but do not define, `__llvm2cprover_object_upto(ptr,
size)` with a `size_t` size, and return a direct call to it. The call evaluates
to `ptr` and sizes the frame to `size` bytes, a nonzero constant such as
`sizeof *ptr`:

```c
extern void *__llvm2cprover_object_upto(void *, __SIZE_TYPE__);

int *assigns_pointee(struct S *p) {
    return __llvm2cprover_object_upto(p->ptr, sizeof *p->ptr);
}
```

Without `__llvm2cprover_object_upto`, the frame is `*ret` at the pointee type
the IR conveys, as for `return &counter;`. A returned pointer with no such
type, or only a byte type, fails closed.

For an external declaration that is not selected for replacement, a nonempty
`assigns` frame also generates a stub body that havocs the declared objects, so
plain `cbmc` sees the intended writes without contract-mode flags. Defined
function bodies are never modified.

### Replacement

Repeat `--replace-with-contract <function>` to replace selected direct calls:

```sh
llvm2cprover increment.bc --contracts increment.toml \
  --replace-with-contract increment -o increment.goto
cbmc increment.goto --function main
```

The original target body remains in the GOTO program. A replacement asserts
`requires`, captures the snapshot, evaluates every `assigns` helper in the
pre-state, then havocs their returned objects, creates a nondeterministic
result, assumes `ensures`, and returns that result. The manifest must contain
an explicit `assigns` key. Replacement and `model` are mutually exclusive.

For variadic targets, helpers summarize the fixed parameters and the
replacement ignores extra arguments. Native assigns metadata is not available
for variadic symbols, so selected variadic replacement enforces its frame in
the synthesized replacement body; unselected variadic contracts with `assigns`
fail closed.

### Enforcement

Select exactly one preserved target with `--enforce-contract <function>`. Each
translation contains one enforcement obligation because the CBMC workflow
verifies one harness/specification pair at a time.

For the example above:

```sh
llvm2cprover increment.bc --contracts increment.toml \
  --enforce-contract increment -o increment.goto
goto-cc increment.goto \
  --function __llvm2cprover_contract_enforcement_increment \
  -o increment.linked.goto
goto-instrument \
  --dfcc __llvm2cprover_contract_enforcement_increment \
  --no-malloc-may-fail \
  --enforce-contract increment/__llvm2cprover_contract_spec_increment \
  increment.linked.goto increment.enforced.goto
cbmc increment.enforced.goto
```

The generated harness assumes `requires`, captures `snapshot`, computes the
writable frame, calls the real target body, and asserts `ensures`. `goto-cc
--function` also creates CBMC's entry point and initialization function. The
DFCC pass checks that writes stay inside the attached frame; running the
uninstrumented harness alone is not a frame proof.

Generated harness and specification names use the sanitized target symbol:

- `__llvm2cprover_contract_enforcement_<symbol>`
- `__llvm2cprover_contract_spec_<symbol>`

Every helper selected for enforcement must be a compiled definition.
Enforcement cannot be combined with replacement or a trusted `model`.

### Trusted function models

A `model` redirects ordinary direct calls to a helper with the target's
parameter and return types:

```toml
[functions.read_counter]
model = "__model_read_counter"
```

Models are trusted assumptions, not contract proofs. Any model or unresolved
helper relied upon by a translation is recorded by `--report`.

Indirect calls reach a model only under `--fp-groups` (see
[Indirect-call groups](#indirect-call-groups)); otherwise they call the target
itself. An empty group table routes every indirect call to `read_counter`
through its model:

```toml
# groups.toml
[groups]
```

```sh
llvm2cprover example.bc --entry main --contracts models.toml \
  --fp-groups groups.toml -o example.goto
```

A model can also stand in for an LLVM intrinsic, named exactly as declared in
the module, including any overload suffix. It takes precedence over a built-in
lowering, and is the only directive an intrinsic accepts:

```toml
[functions."llvm.x86.sse2.pmovmskb.128"]
model = "__model_pmovmskb128"
```

## Inline-assembly models

The same manifest format can map exact LLVM inline-assembly metadata to a
defined model function:

```toml
[[inline_asm]]
asm = "opaque $0"
constraints = "=r,r"
dialect = "att"
side_effects = true
align_stack = false
function = "read_counter" # optional enclosing-function qualifier
signature = "i32 (i32)"   # optional LLVM call-signature qualifier
model = "__model_read_counter"
```

All assembly properties are matched exactly, including `signature` when set
(matched verbatim against LLVM's canonical `<ret> (<arg>, ...)` format). The
model must be defined and non-variadic, and its parameter and return types must
exactly match the assembly call. LLVM represents multiple assembly outputs as an
aggregate return, so the model must return the identical aggregate type.

Generate deterministic stubs for every unmatched inline-assembly template in a
module before writing models by hand:

```sh
llvm2cprover --emit-asm-manifest input.bc > inline-asm.toml
```

Repeat `--contracts` to omit sites already covered by existing manifests. Pass
`--pre-passes` to run LLVM passes first, and pass `--entry` to restrict
generation to the reachable cone (including global constructors). The generated
TOML is written to standard output, while template and site counts go to
standard error so redirection remains safe. Each entry records the enclosing
functions and required LLVM model signature in comments, and emits a `signature`
qualifier so incremental manifests built with `--contracts` across `--entry`
cones do not capture incompatible sites and distinguish polymorphic sites even
inside the same function. Unwind-capable and module-level assembly are reported
but omitted because call-site model mappings cannot replace them.

For `callbr`/asm-goto, the model executes once for the assembly effects, then
verification considers the fallthrough and every indirect successor with normal
LLVM PHI-edge semantics. A matching model takes precedence over barrier
elision. Without one, empty and comment-only compiler barriers in ordinary calls
remain no-ops only when they return void or have a single output tied to their
only input (`"=r,0"`, as `"+r"` lowers); other result-producing barriers need a
model. A `callbr` always requires a model because it may transfer
control to an indirect destination.

## Automation

### Translation reports

`--report <file.json>` writes a deterministic assumption and stub inventory
after successful translation. It includes:

- referenced-but-undefined input functions, omitting unused declarations
- referenced-but-undefined external globals, omitting unused declarations
- every enabled approximation actually taken, with its enclosing function (if
  any) and best-effort source location
- every compiled inline-assembly model actually used
- contracts used for ordinary instrumentation or replacement
- the selected enforcement obligation
- the resolved machine model, raw target triple, and data layout
- the `--pre-passes` pipeline, if any

The report has a numeric `schema_version`. Contract entries identify their
`reliance` as `instrumentation`, `replacement`, or `enforcement`. The current
`discharged: true` value means the emitted artifact contains the selected
enforcement obligation; it is not a CBMC proof result. Trusted mappings and
replacements report `discharged: false`.

### Machine-readable diagnostics

`--diagnostics json` writes exactly one JSON object to standard error when
translation fails. Every object contains `kind` and `message`;
unsupported-feature errors also contain `unsupported_feature` and may include
`symbol` and structured `location` context. The default, `--diagnostics text`,
preserves human-readable errors.

## Design

```text
LLVM IR / bitcode
  -> inkwell
  -> llvm2cprover lowering
  -> cprover_bindings
  -> GOTO binary
  -> CBMC
```

Unsupported features fail at the point where lowering would otherwise become
unsound.

## References

- [CBMC](https://www.cprover.org/cbmc/), the bounded model checker that consumes the generated GOTO
  binaries
- [Kani](https://model-checking.github.io/kani/), whose `cprover_bindings` crate provides the GOTO
  representation used here
- [llvm2goto](https://github.com/sbjoshi/llvm2goto), another LLVM-to-CPROVER translator

## License

llvm2cprover is licensed under the [Apache License 2.0](LICENSE).

The bundled `cprover_bindings` crate, provided through the Kani submodule in
`third_party/`, is licensed under Apache-2.0 OR MIT.
