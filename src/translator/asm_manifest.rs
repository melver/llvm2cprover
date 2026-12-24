// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! Inventory and manifest generation for LLVM inline assembly.
//!
//! Scanning uses the same metadata decoder and empty-barrier classification as
//! instruction lowering. This keeps generated exact-match rules aligned with
//! the rules that consume them, without performing any GOTO lowering.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::ptr;
use std::slice;

use anyhow::{Context as _, Result, bail};
use inkwell::llvm_sys::LLVMTypeKind;
use inkwell::llvm_sys::core::{
    LLVMCountParamTypes, LLVMCountStructElementTypes, LLVMDisposeMessage, LLVMFunctionType,
    LLVMGetCalledFunctionType, LLVMGetCalledValue, LLVMGetElementType, LLVMGetInlineAsmAsmString,
    LLVMGetInlineAsmCanUnwind, LLVMGetInlineAsmConstraintString, LLVMGetInlineAsmDialect,
    LLVMGetInlineAsmHasSideEffects, LLVMGetInlineAsmNeedsAlignedStack, LLVMGetModuleInlineAsm,
    LLVMGetParamTypes, LLVMGetReturnType, LLVMGetStructName, LLVMGetTargetExtTypeNumTypeParams,
    LLVMGetTargetExtTypeTypeParam, LLVMGetTypeKind, LLVMIsAInlineAsm, LLVMIsLiteralStruct,
    LLVMPrintTypeToString, LLVMStructGetTypeAtIndex,
};
use inkwell::llvm_sys::prelude::{LLVMTypeRef, LLVMValueRef};
use inkwell::module::Module;
use inkwell::types::AnyType;
use inkwell::values::{AsValueRef, InstructionOpcode, InstructionValue};

use serde::Serialize;

use crate::contracts::{ContractMap, InlineAsmDialect, InlineAsmModel, InlineAsmSite};

use super::symbols::ConeOfInfluence;

/// Wrapper matching the manifest's `[[inline_asm]]` array-of-tables shape.
#[derive(Serialize)]
struct ManifestSkeleton {
    inline_asm: Vec<InlineAsmModel>,
}

/// One of LLVM's pointer/length inline-assembly string accessors.
type InlineAsmStringGetter =
    unsafe extern "C" fn(LLVMValueRef, *mut usize) -> *const std::os::raw::c_char;

/// Exact LLVM metadata shared by manifest generation and instruction lowering.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct InlineAsmMetadata {
    pub(crate) asm: String,
    pub(crate) constraints: String,
    pub(crate) dialect: InlineAsmDialect,
    pub(crate) side_effects: bool,
    pub(crate) align_stack: bool,
    pub(crate) can_unwind: bool,
}

/// A generated, redirectable inline-assembly manifest and its inventory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AsmManifest {
    /// TOML skeleton suitable for writing directly to a manifest file.
    pub toml: String,
    /// Number of distinct exact-match templates emitted.
    pub distinct_templates: usize,
    /// Number of unmatched call sites represented by the emitted templates.
    pub sites: usize,
    /// Number of unwind-capable sites omitted because models cannot replace them.
    pub unwind_sites: usize,
    /// Whether unsupported module-level assembly was present and omitted.
    pub has_module_asm: bool,
}

/// The owned form of [`InlineAsmSite`]'s exact-match key, used to group sites.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct TemplateKey {
    asm: String,
    constraints: String,
    dialect: InlineAsmDialect,
    side_effects: bool,
    align_stack: bool,
}

impl TemplateKey {
    /// Build the manifest entry this template needs, with a placeholder model to fill in.
    ///
    /// Going through [`InlineAsmModel`] means the emitted schema is the one the loader parses;
    /// a new manifest field breaks this constructor instead of silently going unemitted.
    fn into_model(self, function: Option<String>, signature: Option<String>) -> InlineAsmModel {
        InlineAsmModel {
            asm: self.asm,
            constraints: self.constraints,
            dialect: self.dialect,
            side_effects: self.side_effects,
            align_stack: self.align_stack,
            function,
            signature,
            model: "...".to_owned(),
        }
    }
}

#[derive(Debug, Default)]
struct TemplateSites {
    /// Enclosing function name to the LLVM signatures its sites require.
    functions: BTreeMap<String, BTreeSet<String>>,
    /// Distinct LLVM signatures to the model-signature comment and enclosing functions.
    by_signature: BTreeMap<String, (String, BTreeSet<String>)>,
    sites: usize,
    function_conflict: bool,
}

/// Scan a parsed module and render models for every unmatched, modellable assembly site.
pub(crate) fn generate(
    module: &Module<'_>,
    contracts: &ContractMap,
    cone: Option<&ConeOfInfluence>,
) -> Result<AsmManifest> {
    let has_module_asm = has_module_inline_asm(module);
    let mut templates = BTreeMap::<TemplateKey, TemplateSites>::new();
    let mut unwind_sites = 0;

    for function in module.get_functions() {
        let function_name = function.get_name().to_string_lossy().into_owned();
        if cone.is_some_and(|cone| !cone.lowered_functions.contains(&function_name)) {
            continue;
        }
        for block in function.get_basic_blocks() {
            for instruction in block.get_instructions() {
                let opcode = instruction.get_opcode();
                if !matches!(
                    opcode,
                    InstructionOpcode::Call | InstructionOpcode::Invoke | InstructionOpcode::CallBr
                ) {
                    continue;
                }
                let raw_instruction = instruction.as_value_ref();
                // SAFETY: `raw_instruction` is a call/invoke/callbr, i.e. a `CallBase`.
                let raw_asm = unsafe { LLVMGetCalledValue(raw_instruction) };
                // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
                if unsafe { LLVMIsAInlineAsm(raw_asm) }.is_null() {
                    continue;
                }
                let metadata = decode_inline_asm(raw_asm)?;
                if is_elided_barrier(instruction, &metadata) {
                    continue;
                }
                if metadata.can_unwind {
                    unwind_sites += 1;
                    continue;
                }

                let signature = inline_asm_signature(instruction)?;
                let site = InlineAsmSite {
                    asm: &metadata.asm,
                    constraints: &metadata.constraints,
                    dialect: metadata.dialect,
                    side_effects: metadata.side_effects,
                    align_stack: metadata.align_stack,
                    function: &function_name,
                    signature: &signature,
                };
                if contracts.inline_asm_model(&site).is_some() {
                    continue;
                }

                let model_signature = inline_asm_model_signature(instruction, &signature)?;
                let key = TemplateKey {
                    asm: metadata.asm,
                    constraints: metadata.constraints,
                    dialect: metadata.dialect,
                    side_effects: metadata.side_effects,
                    align_stack: metadata.align_stack,
                };
                // Any rule already qualifying this template by function in an existing manifest
                // must not be overlapped by the emitted stub: carry forward the function qualifier.
                let sites = templates
                    .entry(key)
                    .or_insert_with_key(|key| TemplateSites {
                        function_conflict: contracts.inline_asm_models().any(|mapping| {
                            mapping.function.is_some()
                                && mapping.same_assembly(
                                    &key.asm,
                                    &key.constraints,
                                    key.dialect,
                                    key.side_effects,
                                    key.align_stack,
                                )
                        }),
                        ..TemplateSites::default()
                    });
                sites
                    .functions
                    .entry(function_name.clone())
                    .or_default()
                    .insert(signature.clone());
                sites
                    .by_signature
                    .entry(signature)
                    .or_insert_with(|| (model_signature, BTreeSet::new()))
                    .1
                    .insert(function_name.clone());
                sites.sites += 1;
            }
        }
    }

    let site_count = templates.values().map(|entry| entry.sites).sum();
    let mut toml = String::new();
    for (index, (template, sites)) in templates.iter().enumerate() {
        if index != 0 {
            toml.push('\n');
        }
        // Always qualify emitted stubs by signature so incremental manifests built with
        // `--contracts` across `--entry` cones never capture incompatible call sites.
        if sites.function_conflict {
            let mut entry_index = 0;
            for (function, signatures) in &sites.functions {
                for signature in signatures {
                    if entry_index != 0 {
                        toml.push('\n');
                    }
                    entry_index += 1;
                    let (model_signature, _) = &sites.by_signature[signature];
                    render_entry(
                        &mut toml,
                        template.clone(),
                        model_signature,
                        slice::from_ref(function),
                        Some(function.clone()),
                        signature.clone(),
                    )?;
                }
            }
        } else {
            for (sig_index, (signature, (model_signature, functions))) in
                sites.by_signature.iter().enumerate()
            {
                if sig_index != 0 {
                    toml.push('\n');
                }
                let functions = functions.iter().cloned().collect::<Vec<_>>();
                render_entry(
                    &mut toml,
                    template.clone(),
                    model_signature,
                    &functions,
                    None,
                    signature.clone(),
                )?;
            }
        }
    }

    Ok(AsmManifest {
        distinct_templates: templates.len(),
        sites: site_count,
        unwind_sites,
        has_module_asm,
        toml,
    })
}

fn render_entry(
    output: &mut String,
    template: TemplateKey,
    model_signature: &str,
    functions: &[String],
    function_qualifier: Option<String>,
    signature_qualifier: String,
) -> Result<()> {
    output.push_str("# Enclosing functions: ");
    output.push_str(
        &functions
            .iter()
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", "),
    );
    output.push('\n');
    output.push_str("# Required model signature: ");
    output.push_str(model_signature);
    output.push('\n');
    let skeleton = ManifestSkeleton {
        inline_asm: vec![template.into_model(function_qualifier, Some(signature_qualifier))],
    };
    output.push_str(
        &toml::to_string(&skeleton).context("failed to render inline-assembly manifest")?,
    );
    Ok(())
}

/// Decode exactly the metadata used by [`InlineAsmSite`] matching.
pub(crate) fn decode_inline_asm(asm: LLVMValueRef) -> Result<InlineAsmMetadata> {
    Ok(InlineAsmMetadata {
        asm: inline_asm_string(asm, LLVMGetInlineAsmAsmString, "template")?,
        constraints: inline_asm_string(asm, LLVMGetInlineAsmConstraintString, "constraints")?,
        // SAFETY: Callers pass only values that passed `LLVMIsAInlineAsm`.
        dialect: match unsafe { LLVMGetInlineAsmDialect(asm) } {
            inkwell::llvm_sys::LLVMInlineAsmDialect::LLVMInlineAsmDialectATT => {
                InlineAsmDialect::Att
            }
            inkwell::llvm_sys::LLVMInlineAsmDialect::LLVMInlineAsmDialectIntel => {
                InlineAsmDialect::Intel
            }
        },
        // SAFETY: `asm` is an `InlineAsm`, as for `dialect`.
        side_effects: unsafe { LLVMGetInlineAsmHasSideEffects(asm) != 0 },
        // SAFETY: `asm` is an `InlineAsm`, as for `dialect`.
        align_stack: unsafe { LLVMGetInlineAsmNeedsAlignedStack(asm) != 0 },
        // SAFETY: `asm` is an `InlineAsm`, as for `dialect`.
        can_unwind: unsafe { LLVMGetInlineAsmCanUnwind(asm) != 0 },
    })
}

/// Whether lowering elides this unmodeled site as a no-op barrier instead of failing closed.
///
/// Manifest generation and `try_lower_inline_asm_call` must agree: a site the generator omits
/// but lowering still demands a model for would leave a gap the skeleton never mentions.
///
/// A non-void site is elided as `result = arg0` only when its single direct output is tied to
/// its only input (`"=r,0"`, which is also how `"+r"` lowers): an empty template leaves that
/// register unchanged, whereas an untied output holds whatever the register happened to contain.
pub(crate) fn is_elided_barrier(
    instruction: InstructionValue<'_>,
    metadata: &InlineAsmMetadata,
) -> bool {
    // A callbr can select an indirect successor even with an empty template, so it always
    // needs a model for its control-flow effect.
    if instruction.get_opcode() == InstructionOpcode::CallBr
        || metadata.can_unwind
        || !inline_asm_is_empty(&metadata.asm)
    {
        return false;
    }
    if instruction.get_type().is_void_type() {
        return true;
    }
    let constraints = (metadata.constraints.split(','))
        .filter(|constraint| !constraint.starts_with('~'))
        .collect::<Vec<_>>();
    // A result needs a direct output, which comes first; valid IR then has one argument.
    matches!(constraints[..], [_, "0"])
        && (instruction.get_operand(0).and_then(|op| op.value()))
            .is_some_and(|arg| arg.get_type().as_any_type_enum() == instruction.get_type())
}

/// Empty and comment-only templates have no machine-level state effect.
pub(crate) fn inline_asm_is_empty(asm: &str) -> bool {
    asm.lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    })
}

pub(crate) fn has_module_inline_asm(module: &Module<'_>) -> bool {
    let mut len = 0;
    // SAFETY: `module` is borrowed, so its raw module pointer is live for the call.
    let ptr = unsafe { LLVMGetModuleInlineAsm(module.as_mut_ptr(), &mut len) };
    !ptr.is_null() && len != 0
}

fn inline_asm_string(
    asm: LLVMValueRef,
    getter: InlineAsmStringGetter,
    field: &str,
) -> Result<String> {
    let mut len = 0;
    // SAFETY: `getter` is an `LLVMGetInlineAsm*String` accessor; callers pass an `InlineAsm`.
    let ptr = unsafe { getter(asm, &mut len) };
    if ptr.is_null() || len == 0 {
        return Ok(String::new());
    }
    // SAFETY: LLVM returned a non-null pointer to `len` bytes owned by the live `InlineAsm`.
    std::str::from_utf8(unsafe { slice::from_raw_parts(ptr.cast::<u8>(), len) })
        .map(str::to_owned)
        .with_context(|| format!("inline-assembly {field} is not valid UTF-8"))
}

/// Canonical LLVM call signature (`<ret> (<arg>, ...)`) for one inline-assembly site.
pub(crate) fn inline_asm_signature(instruction: InstructionValue<'_>) -> Result<String> {
    let fn_ty = called_function_type(instruction)?;
    if has_unnamed_identified_struct(fn_ty) {
        bail!(
            "inline-assembly signature uses an unnamed identified struct type, which has no \
             stable canonical name across LLVM contexts"
        );
    }
    Ok(llvm_type_to_string(fn_ty))
}

/// Format `<ret> @model(<arg>, ...)` for the `# Required model signature:` comment without
/// splitting inside quoted struct names that contain ` (`.
fn inline_asm_model_signature(
    instruction: InstructionValue<'_>,
    signature: &str,
) -> Result<String> {
    let fn_ty = called_function_type(instruction)?;
    // SAFETY: `fn_ty` is a live `LLVMFunctionTypeKind` returned by `LLVMGetCalledFunctionType`.
    let ret_ty = unsafe { LLVMGetReturnType(fn_ty) };
    // Printing `ret_ty` inside a function type prints named structs by compact name (`%S`),
    // matching `signature` instead of expanding `%S = type { ... }`.
    // SAFETY: `ret_ty` is the valid return type of `fn_ty`.
    let ret_fn = unsafe { LLVMFunctionType(ret_ty, ptr::null_mut(), 0, 0) };
    let ret_sig = llvm_type_to_string(ret_fn);
    let ret = ret_sig.strip_suffix(" ()").unwrap_or(&ret_sig);
    let args = signature
        .strip_prefix(ret)
        .and_then(|rest| rest.strip_prefix(' '))
        .unwrap_or("()");
    Ok(format!("{ret} @model{args}"))
}

fn called_function_type(instruction: InstructionValue<'_>) -> Result<LLVMTypeRef> {
    if !matches!(
        instruction.get_opcode(),
        InstructionOpcode::Call | InstructionOpcode::Invoke | InstructionOpcode::CallBr
    ) {
        bail!("expected call, invoke, or callbr instruction for inline-assembly signature");
    }
    // SAFETY: Opcode check above guarantees `instruction` is a `CallBase`.
    let fn_ty = unsafe { LLVMGetCalledFunctionType(instruction.as_value_ref()) };
    if fn_ty.is_null() {
        bail!("inline-assembly call has no called function type");
    }
    Ok(fn_ty)
}

fn has_unnamed_identified_struct(ty: LLVMTypeRef) -> bool {
    // SAFETY: Callers pass a live non-null `LLVMTypeRef`.
    let kind = unsafe { LLVMGetTypeKind(ty) };
    match kind {
        LLVMTypeKind::LLVMFunctionTypeKind => {
            // SAFETY: `ty` has `LLVMFunctionTypeKind`.
            let ret = unsafe { LLVMGetReturnType(ty) };
            if has_unnamed_identified_struct(ret) {
                return true;
            }
            // SAFETY: `ty` has `LLVMFunctionTypeKind`.
            let count = unsafe { LLVMCountParamTypes(ty) } as usize;
            let mut params = vec![ptr::null_mut(); count];
            if count != 0 {
                // SAFETY: `params` has length `count == LLVMCountParamTypes(ty)`.
                unsafe { LLVMGetParamTypes(ty, params.as_mut_ptr()) };
            }
            params.into_iter().any(has_unnamed_identified_struct)
        }
        LLVMTypeKind::LLVMStructTypeKind => {
            // SAFETY: `ty` has `LLVMStructTypeKind`.
            let is_literal = unsafe { LLVMIsLiteralStruct(ty) != 0 };
            if is_literal {
                // SAFETY: `ty` has `LLVMStructTypeKind`.
                let count = unsafe { LLVMCountStructElementTypes(ty) };
                (0..count).any(|index| {
                    // SAFETY: `index < LLVMCountStructElementTypes(ty)`.
                    let elem = unsafe { LLVMStructGetTypeAtIndex(ty, index) };
                    has_unnamed_identified_struct(elem)
                })
            } else {
                // SAFETY: `ty` is an identified struct (`!is_literal`).
                let name = unsafe { LLVMGetStructName(ty) };
                if name.is_null() {
                    return true;
                }
                // SAFETY: `LLVMGetStructName` returned a non-null NUL-terminated string.
                unsafe { CStr::from_ptr(name) }.to_bytes().is_empty()
            }
        }
        LLVMTypeKind::LLVMArrayTypeKind
        | LLVMTypeKind::LLVMVectorTypeKind
        | LLVMTypeKind::LLVMScalableVectorTypeKind => {
            // SAFETY: Arrays and vectors have an element type for `LLVMGetElementType`.
            let elem = unsafe { LLVMGetElementType(ty) };
            has_unnamed_identified_struct(elem)
        }
        LLVMTypeKind::LLVMTargetExtTypeKind => {
            // SAFETY: `ty` has `LLVMTargetExtTypeKind`.
            let count = unsafe { LLVMGetTargetExtTypeNumTypeParams(ty) };
            (0..count).any(|index| {
                // SAFETY: `index < LLVMGetTargetExtTypeNumTypeParams(ty)`.
                let param = unsafe { LLVMGetTargetExtTypeTypeParam(ty, index) };
                has_unnamed_identified_struct(param)
            })
        }
        _ => false,
    }
}

fn llvm_type_to_string(ty: LLVMTypeRef) -> String {
    // SAFETY: `ty` is a live `LLVMTypeRef`; `LLVMPrintTypeToString` allocates a C string.
    let raw = unsafe { LLVMPrintTypeToString(ty) };
    // SAFETY: `raw` is a NUL-terminated string allocated by LLVM.
    let text = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: `raw` was returned by `LLVMPrintTypeToString` and has not been freed.
    unsafe { LLVMDisposeMessage(raw) };
    text
}
