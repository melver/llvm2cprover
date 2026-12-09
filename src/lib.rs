// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! Public API for translating LLVM IR into CBMC GOTO binaries.
//!
//! The library surface stays intentionally small:
//!
//! - [`translate`] is the one-shot entry point used by the CLI
//! - [`emit_asm_manifest`] inventories unmatched inline assembly without lowering
//! - [`Config`] carries stable translation options
//! - [`translator`] owns LLVM parsing, lowering, diagnostics, and emission
//! - [`contracts`] owns external contract and inline-assembly model manifests
//!
//! More detailed lowering rules live next to the implementation so the code,
//! rather than a separate architecture document, remains the durable source of
//! truth.

#![warn(missing_docs)]

pub mod contracts;
pub mod translator;
pub mod util;

use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::Result;

pub use translator::{
    AsmManifest, Diagnostic, JsonDiagnostic, TranslationInput, Translator, emit_asm_manifest,
};

/// Input encoding selection for LLVM ingestion.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputFormat {
    /// Infer from the file extension (`.bc`, `.ll`), else from the bitcode magic.
    #[default]
    Auto,
    /// LLVM bitcode.
    Bitcode,
    /// Textual LLVM IR.
    LlvmIr,
}

/// Machine model selection for emitted GOTO programs.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MachineModel {
    /// Infer from the module's data layout and target triple.
    #[default]
    Auto,
    /// 32-bit `int`, `long` and pointers.
    Ilp32,
    /// 32-bit `int`; 64-bit `long` and pointers (Unix-like 64-bit targets).
    Lp64,
    /// 32-bit `int` and `long`; 64-bit `long long` and pointers (64-bit Windows).
    Llp64,
}

/// An explicitly selectable translation approximation.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum UnsoundFeature {
    /// Ignore LLVM variadic-list setup and teardown intrinsics.
    VarArgs,
    /// Ignore module-level inline assembly, which may define symbols or run code (e.g. from
    /// `.init_array`) outside any call path.
    ModuleAsm,
    /// Ignore `llvm.global_dtors` and `.fini_array`, which run after the entry returns.
    GlobalDtors,
    /// Assume `extern_weak` symbols are linked, although an unresolved one is null.
    ExternWeak,
    /// Ignore fast-math flags and verify the IEEE result, although they make some results
    /// poison (`nnan`, `ninf`) or allow results other than the IEEE one.
    FastMath,
    /// Ignore poison-generating flags (`nsw`, `nuw`, `exact`, `disjoint`, `nneg`, `samesign`) and
    /// use the plain result, although a violated flag makes it `poison`, which LLVM may replace.
    PoisonFlags,
}

impl UnsoundFeature {
    /// Every approximation class implemented by this version of llvm2cprover.
    pub const ALL: &'static [UnsoundFeature] = &[
        Self::VarArgs,
        Self::ModuleAsm,
        Self::GlobalDtors,
        Self::ExternWeak,
        Self::FastMath,
        Self::PoisonFlags,
    ];

    /// Stable command-line and report name for this approximation class.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VarArgs => "varargs",
            Self::ModuleAsm => "module-asm",
            Self::GlobalDtors => "global-dtors",
            Self::ExternWeak => "extern-weak",
            Self::FastMath => "fast-math",
            Self::PoisonFlags => "poison-flags",
        }
    }
}

/// An explicitly selectable behavior stricter than LLVM semantics: it may report undefined
/// behavior that LLVM would not exhibit, but never hides any.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum StrictFeature {
    /// Assert the `exact`, `disjoint`, `nneg`, `trunc nuw`/`nsw`, and `samesign` flags rather
    /// than turning a violating result into `poison`. Violating a flag is undefined behavior
    /// only if the `poison` is used, so this rejects, e.g., a speculated flagged instruction
    /// whose result is discarded; in exchange, verification avoids the free nondet values
    /// `poison` introduces. `nsw`/`nuw` on `add`, `sub`, `mul`, and `shl` stay `poison`: `-O2`
    /// routinely speculates them, and they overlap with C signed-overflow checks.
    PoisonFlags,
}

impl MachineModel {
    /// Stable command-line and report name for this model.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ilp32 => "ilp32",
            Self::Lp64 => "lp64",
            Self::Llp64 => "llp64",
        }
    }
}

/// Explicitly enabled unsound translation approximations.
///
/// The default is empty and therefore fail-closed. Stateful inline assembly is
/// deliberately not represented here because it has no bounded approximation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UnsoundOptions {
    features: BTreeSet<UnsoundFeature>,
}

impl UnsoundOptions {
    /// Enable every approximation implemented by this version of llvm2cprover.
    pub fn all() -> Self {
        Self::new(UnsoundFeature::ALL.iter().copied())
    }

    /// Enable exactly the listed approximation classes.
    pub fn new(features: impl IntoIterator<Item = UnsoundFeature>) -> Self {
        Self {
            features: features.into_iter().collect(),
        }
    }

    /// Return whether one approximation class is enabled.
    pub fn contains(&self, feature: UnsoundFeature) -> bool {
        self.features.contains(&feature)
    }

    /// Return whether no unsound approximations are enabled.
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }
}

/// Top-level translation configuration shared by the CLI and library API.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Config {
    /// Output `.goto` path. Defaults to `<input>.goto` or `a.goto` for stdin.
    pub output: Option<PathBuf>,
    /// Entry-point functions used to restrict lowering to the reachable cone of influence.
    ///
    /// When empty (the default), every defined function and global in the module is lowered.
    pub entry: BTreeSet<String>,
    /// TOML contract and inline-assembly model manifests loaded alongside the module.
    pub contracts: Vec<PathBuf>,
    /// Functions whose direct calls are replaced by their manifest contracts.
    ///
    /// Replacement is explicit per translation. Each selected function must have a contract
    /// with an explicitly present `assigns` clause, including `assigns = []` for a pure function.
    pub replace_with_contract: BTreeSet<String>,
    /// The function for which a contract-checking harness is emitted.
    ///
    /// At most one function may be selected. Enforcement preserves and calls the real
    /// implementation. The selected function must be
    /// defined, non-variadic, non-recursive, and have an explicit `assigns` clause. The generated
    /// harness checks pre/postconditions; CBMC's dynamic-frame pass checks the attached frame.
    pub enforce_contract: BTreeSet<String>,
    /// Prefix applied to translated LLVM function and global definitions.
    ///
    /// External declarations, LLVM intrinsics, and verifier/runtime symbols remain unprefixed.
    /// Manifests keep naming original LLVM symbols and are mapped along with the module.
    pub rename_prefix: Option<String>,
    /// Write the module after the LLVM IR transformations (`pre_passes`, `rename_prefix`) as
    /// bitcode to `output`, which is then required, instead of lowering it to GOTO.
    pub emit_llvm: bool,
    /// Machine model used for emitted GOTO types and builtins. `Auto` infers from the module.
    pub machine_model: MachineModel,
    /// LLVM input format override. `Auto` detects bitcode vs textual IR.
    pub input_format: InputFormat,
    /// Explicitly enabled, documented unsound fallbacks for coverage probing.
    ///
    /// Constructs whose effects cannot be bounded, such as unmatched target inline assembly,
    /// still fail closed.
    pub unsound: UnsoundOptions,
    /// Explicitly enabled behaviors stricter than LLVM semantics.
    pub strict: BTreeSet<StrictFeature>,
    /// Optional path for a deterministic JSON assumption and stub inventory.
    pub report: Option<PathBuf>,
    /// Optional TOML file of function groups (`[groups] name = ["fn", ...]`) for indirect calls.
    ///
    /// When set (requires `entry`), each indirect call or invoke is lowered to an explicit
    /// dispatch over the address-taken functions in the cone with the call's exact LLVM function
    /// type, keeping only those in the caller's group or in no group; any other target value
    /// fails an assertion and ends the path. Ungrouped callers see every type-compatible
    /// candidate. Groups name module functions after `rename_prefix`; unknown names are errors.
    pub fp_groups: Option<PathBuf>,
    /// Also emit goto-converted function bodies (CBMC's `goto_convert`), as consumers other than
    /// CBMC, notably ESBMC, require. CBMC uses them instead of converting on load.
    pub goto_convert: bool,
    /// Target ESBMC: implies `goto_convert`, and rejects `enforce_contract` (which needs CBMC's
    /// DFCC pass), constructors such as `llvm.global_ctors` and `.init_array` (which ESBMC
    /// ignores), and definitions of C runtime functions that ESBMC models.
    pub esbmc: bool,
    /// LLVM pass pipeline (`opt -passes=` syntax, e.g. `sroa`) run on the verified module before
    /// any other step.
    ///
    /// The result verifies the optimized module, not the input: passes may remove undefined
    /// behavior that verification would otherwise report (SROA drops out-of-bounds constant
    /// accesses to allocas) or refine `undef` to fewer behaviors.
    pub pre_passes: Option<String>,
    /// Skip LLVM's verifier on the input, and on the output of `pre_passes`. Invalid IR is
    /// unsupported: it may then crash, fail to translate, or translate wrongly.
    pub no_verify: bool,
}

/// Translate one LLVM module into a `.goto` binary.
///
/// The input may come from a file or stdin. Parsing, lowering, contract
/// injection, and final serialization are all performed in one pass through the
/// [`translator::Translator`] entry point.
pub fn translate(input: TranslationInput, config: Config) -> Result<()> {
    Translator::new(config).translate(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn translate_writes_minimal_goto_file() {
        let input = std::env::temp_dir().join(format!(
            "llvm2cprover-{}-{}.ll",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time before unix epoch")
                .as_nanos()
        ));
        let path = std::env::temp_dir().join(format!(
            "llvm2cprover-{}-{}.goto",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time before unix epoch")
                .as_nanos()
        ));
        fs::write(&input, "define void @f() {\nentry:\n  ret void\n}\n")
            .expect("failed to write temporary LLVM IR input");

        let result = translate(
            TranslationInput::Path(input.clone()),
            Config {
                output: Some(path.clone()),
                ..Config::default()
            },
        );

        assert!(result.is_ok());
        assert!(path.is_file());

        fs::remove_file(input).expect("failed to remove temporary LLVM IR file");
        fs::remove_file(path).expect("failed to remove temporary goto file");
    }

    #[test]
    fn esbmc_rejects_contract_enforcement() {
        let input =
            std::env::temp_dir().join(format!("llvm2cprover-esbmc-{}.ll", std::process::id()));
        fs::write(&input, "define void @f() {\nentry:\n  ret void\n}\n")
            .expect("failed to write temporary LLVM IR input");
        let result = translate(
            TranslationInput::Path(input.clone()),
            Config {
                esbmc: true,
                enforce_contract: BTreeSet::from(["f".to_owned()]),
                ..Config::default()
            },
        );
        fs::remove_file(input).expect("failed to remove temporary LLVM IR file");
        let error = result
            .expect_err("--esbmc with --enforce-contract")
            .to_string();
        assert!(error.contains("--esbmc"), "{error}");
    }

    #[test]
    fn strict_poison_flags_rejects_unsound_poison_flags() {
        let input = std::env::temp_dir().join(format!(
            "llvm2cprover-strict-unsound-{}.ll",
            std::process::id()
        ));
        fs::write(&input, "define void @f() {\nentry:\n  ret void\n}\n")
            .expect("failed to write temporary LLVM IR input");
        let result = translate(
            TranslationInput::Path(input.clone()),
            Config {
                unsound: UnsoundOptions::all(),
                strict: BTreeSet::from([StrictFeature::PoisonFlags]),
                ..Config::default()
            },
        );
        fs::remove_file(input).expect("failed to remove temporary LLVM IR file");
        let error = result
            .expect_err("--strict=poison-flags with --unsound=poison-flags")
            .to_string();
        assert!(error.contains("--strict=poison-flags"), "{error}");
    }
}
