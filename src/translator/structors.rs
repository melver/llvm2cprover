// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! Global constructors and destructors (`llvm.global_ctors` / `llvm.global_dtors`).

use anyhow::{Result, anyhow, bail};
use inkwell::llvm_sys::LLVMTypeKind;
use inkwell::llvm_sys::core::{
    LLVMGetAggregateElement, LLVMGetArrayLength2, LLVMGetFirstUse, LLVMGetTypeKind, LLVMIsNull,
    LLVMTypeOf,
};
use inkwell::module::{Linkage, Module};
use inkwell::values::{AsValueRef, BasicValueEnum, FunctionValue, GlobalValue};

use super::{Diagnostic, UnsupportedFeature, unwrap_global_alias};
use crate::{UnsoundFeature, UnsoundOptions};

pub(super) const GLOBAL_CTORS: &str = "__llvm2cprover_global_ctors";

/// Replace `llvm.global_ctors` with one function, `{prefix}{GLOBAL_CTORS}`, that calls the
/// constructors in priority order, and return its name (`None` without constructors). The
/// caller gives it CBMC's `constructor` return type, which makes `__CPROVER_initialize` call it
/// before the entry, as for C's `__attribute__((constructor))`. CBMC would order several such
/// functions by name, hence one; the prefix keeps variants renamed for linking apart.
pub(super) fn lower_global_ctors(module: &Module<'_>, prefix: &str) -> Result<Option<String>> {
    let Some(global) = module.get_global("llvm.global_ctors") else {
        return Ok(None);
    };
    let mut ctors = structors(global)?;
    unsafe { global.delete() };
    if ctors.is_empty() {
        return Ok(None);
    }
    let name = format!("{prefix}{GLOBAL_CTORS}");
    ctors.sort_by_key(|&(priority, _)| priority);
    let context = module.get_context();
    let function = module.add_function(
        &name,
        context.void_type().fn_type(&[], false),
        Some(Linkage::Internal),
    );
    // LLVM renames the new function if any global value already has the name.
    if function.get_name().to_bytes() != name.as_bytes() {
        bail!("`{name}` collides with an input symbol");
    }
    let builder = context.create_builder();
    builder.position_at_end(context.append_basic_block(function, "entry"));
    for (_, ctor) in ctors {
        builder.build_call(ctor, &[], "")?;
    }
    builder.build_return(None)?;
    Ok(Some(name))
}

/// Fail closed on `llvm.global_dtors` unless `--unsound=global-dtors` drops them; returns whether
/// they were dropped. They run after the entry returns, so dropping them loses only the
/// properties inside them.
pub(super) fn check_global_dtors(module: &Module<'_>, unsound: &UnsoundOptions) -> Result<bool> {
    let Some(global) = module.get_global("llvm.global_dtors") else {
        return Ok(false);
    };
    let dropped = !structors(global)?.is_empty();
    if dropped && !unsound.contains(UnsoundFeature::GlobalDtors) {
        return Err(unsupported(
            "unsupported LLVM feature: llvm.global_dtors (--unsound=global-dtors ignores them)"
                .into(),
        ));
    }
    unsafe { global.delete() };
    Ok(dropped)
}

/// The `(priority, function)` entries of an unused `[N x { i32, ptr, ptr }]` structor array.
/// Null functions are skipped, as LLVM does. The third field names a global whose COMDAT the
/// entry depends on; within one module that global is never discarded, so it is ignored.
fn structors(global: GlobalValue<'_>) -> Result<Vec<(u64, FunctionValue<'_>)>> {
    let name = global.get_name().to_string_lossy().into_owned();
    let array = global.get_initializer().map(|array| array.as_value_ref());
    let Some(array) = array.filter(|&array| unsafe {
        LLVMGetTypeKind(LLVMTypeOf(array)) == LLVMTypeKind::LLVMArrayTypeKind
    }) else {
        bail!("malformed {name}");
    };
    if !unsafe { LLVMGetFirstUse(global.as_value_ref()) }.is_null() {
        return Err(unsupported(format!("unsupported use of {name}")));
    }
    let mut structors = Vec::new();
    let len = unsafe { LLVMGetArrayLength2(LLVMTypeOf(array)) };
    let len = u32::try_from(len).map_err(|_| anyhow!("malformed {name}"))?;
    for index in 0..len {
        let entry = unsafe { LLVMGetAggregateElement(array, index) };
        if entry.is_null() {
            bail!("malformed {name} entry {index}");
        }
        let priority = unsafe { LLVMGetAggregateElement(entry, 0) };
        let function = unsafe { LLVMGetAggregateElement(entry, 1) };
        let is_pointer = |value| unsafe {
            LLVMGetTypeKind(LLVMTypeOf(value)) == LLVMTypeKind::LLVMPointerTypeKind
        };
        if function.is_null() || priority.is_null() || !is_pointer(function) {
            bail!("malformed {name} entry {index}");
        }
        let priority = match unsafe { BasicValueEnum::new(priority) } {
            BasicValueEnum::IntValue(priority) if priority.get_type().get_bit_width() == 32 => {
                priority.get_zero_extended_constant()
            }
            _ => None,
        };
        let Some(priority) = priority else {
            bail!("malformed {name} entry {index}");
        };
        if unsafe { LLVMIsNull(function) } != 0 {
            continue;
        }
        match unsafe { FunctionValue::new(unwrap_global_alias(function)) } {
            Some(function) if function.count_params() == 0 => structors.push((priority, function)),
            _ => {
                return Err(unsupported(format!(
                    "unsupported {name} entry {index}: expected a function without parameters"
                )));
            }
        }
    }
    Ok(structors)
}

fn unsupported(message: String) -> anyhow::Error {
    Diagnostic::unsupported_feature(UnsupportedFeature::Instruction, message).into()
}
