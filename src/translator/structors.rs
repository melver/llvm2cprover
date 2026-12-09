// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! Global constructors and destructors: `llvm.global_ctors` / `llvm.global_dtors` and the ELF
//! `.preinit_array` / `.init_array` / `.fini_array` sections.

use std::ffi::CStr;

use anyhow::{Result, anyhow, bail};
use inkwell::llvm_sys::LLVMTypeKind;
use inkwell::llvm_sys::core::{
    LLVMGetAggregateElement, LLVMGetArrayLength2, LLVMGetFirstUse, LLVMGetNextUse, LLVMGetTypeKind,
    LLVMGetUser, LLVMIsAConstantArray, LLVMIsAGlobalVariable, LLVMIsNull, LLVMTypeOf,
};
use inkwell::llvm_sys::prelude::LLVMValueRef;
use inkwell::module::{Linkage, Module};
use inkwell::values::{AsValueRef, FunctionValue, GlobalValue, IntValue};

use super::{Diagnostic, UnsupportedFeature, unwrap_global_alias};
use crate::{UnsoundFeature, UnsoundOptions};

pub(super) const GLOBAL_CTORS: &str = "__llvm2cprover_global_ctors";

/// Replace `llvm.global_ctors` and the `.preinit_array` / `.init_array` entries with one
/// function, `{prefix}{GLOBAL_CTORS}`, that calls them in the order an ELF linker lays them out,
/// and return its name (`None` without constructors). The caller gives it CBMC's `constructor`
/// return type, which makes `__CPROVER_initialize` call it before the entry, as for C's
/// `__attribute__((constructor))`. CBMC would order several such functions by name, hence one;
/// the prefix keeps variants renamed for linking apart.
///
/// The order is `.preinit_array`, then `.init_array.N` by `N`, then `.init_array`; clang emits
/// default-priority (65535) `llvm.global_ctors` into `.init_array` and the others into
/// `.init_array.N`. Entries within one section keep module order. Section globals stay in the
/// module (`llvm.used` names them), but must have no other uses, so that the entries called are
/// the ones the loader reads. Other init and fini sections fail closed.
pub(super) fn lower_global_ctors(module: &Module<'_>, prefix: &str) -> Result<Option<String>> {
    let mut ctors = Vec::new();
    for function in module.get_functions() {
        if let Some(section) = function.get_section()
            && section_kind(section).is_some()
        {
            return Err(unsupported(format!(
                "unsupported LLVM feature: function in section {section:?}"
            )));
        }
    }
    // Collected first: the loop deletes `llvm.global_ctors`.
    for global in module.get_globals().collect::<Vec<_>>() {
        if global.get_name().to_bytes() == b"llvm.global_ctors" {
            for (priority, ctor) in structors(global)? {
                let priority = if priority == 65535 {
                    u64::MAX
                } else {
                    priority
                };
                ctors.push(((1, priority), ctor));
            }
            // SAFETY: `structors` rejected any use of `global`, and it is not used after this.
            unsafe { global.delete() };
            continue;
        }
        let Some(section) = global.get_section() else {
            continue;
        };
        let key = match section_kind(section) {
            Some(Section::Init(key)) => key,
            Some(Section::Unsupported) => {
                return Err(unsupported(format!(
                    "unsupported LLVM feature: section {section:?}"
                )));
            }
            Some(Section::Fini) | None => continue,
        };
        ctors.extend(section_entries(global)?.into_iter().map(|ctor| (key, ctor)));
    }
    let name = format!("{prefix}{GLOBAL_CTORS}");
    // The unprefixed name is reserved too: renaming leaves it as is.
    if let Some(taken) = [name.as_str(), GLOBAL_CTORS]
        .into_iter()
        .find(|name| module.get_function(name).is_some())
    {
        bail!("`{taken}` collides with an input symbol");
    }
    if ctors.is_empty() {
        return Ok(None);
    }
    ctors.sort_by_key(|&(key, _)| key);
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

/// Fail closed on `llvm.global_dtors` and `.fini_array` entries unless `--unsound=global-dtors`
/// drops them; returns the constructs dropped. They run after the entry returns, so dropping
/// them loses only the properties inside them.
pub(super) fn check_global_dtors(
    module: &Module<'_>,
    unsound: &UnsoundOptions,
) -> Result<Vec<&'static str>> {
    let mut dropped = Vec::new();
    if let Some(global) = module.get_global("llvm.global_dtors") {
        if !structors(global)?.is_empty() {
            dropped.push("llvm.global_dtors");
        }
        // SAFETY: `structors` rejected any use of `global`, and it is not used after this.
        unsafe { global.delete() };
    }
    if module
        .get_globals()
        .any(|global| global.get_section().and_then(section_kind) == Some(Section::Fini))
    {
        dropped.push(".fini_array");
    }
    if let Some(construct) = dropped.first()
        && !unsound.contains(UnsoundFeature::GlobalDtors)
    {
        return Err(unsupported(format!(
            "unsupported LLVM feature: {construct} (--unsound=global-dtors ignores it)"
        )));
    }
    Ok(dropped)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Section {
    /// Runs before the entry; the key orders it.
    Init((u8, u64)),
    /// Runs after the entry returns.
    Fini,
    /// Runs code we do not model: `.ctors`/`.dtors`, `.init`/`.fini`, Mach-O and COFF
    /// initializer sections, and unsorted suffixes.
    Unsupported,
}

/// Classify an init or fini section name; `None` for any other section.
fn section_kind(section: &CStr) -> Option<Section> {
    let section = section.to_str().ok()?;
    let priority = |suffix: &str| match suffix {
        "" => Some(u64::MAX),
        _ => suffix
            .strip_prefix('.')
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u32>().ok())
            .map(u64::from),
    };
    let unsupported_prefix = [".ctors", ".dtors", ".preinit_array"];
    if section == ".preinit_array" {
        Some(Section::Init((0, 0)))
    } else if let Some(suffix) = section.strip_prefix(".init_array") {
        Some(priority(suffix).map_or(Section::Unsupported, |n| Section::Init((1, n))))
    } else if let Some(suffix) = section.strip_prefix(".fini_array") {
        Some(priority(suffix).map_or(Section::Unsupported, |_| Section::Fini))
    } else if unsupported_prefix.iter().any(|p| section.starts_with(p))
        || matches!(section, ".init" | ".fini")
        || matches!(
            section.split(',').nth(1),
            Some("__mod_init_func" | "__mod_term_func")
        )
        || section.starts_with(".CRT$X")
    {
        Some(Section::Unsupported)
    } else {
        None
    }
}

/// The functions of an init section global: one `ptr` or a `[N x ptr]`.
fn section_entries(global: GlobalValue<'_>) -> Result<Vec<FunctionValue<'_>>> {
    let name = global.get_name().to_string_lossy().into_owned();
    let Some(init) = global.get_initializer().map(|init| init.as_value_ref()) else {
        return Err(unsupported(format!(
            "unsupported LLVM feature: init section global {name} without an initializer"
        )));
    };
    let uses = |value| {
        // SAFETY: `value` is a live value; `LLVMGetFirstUse` returns null when it has no uses.
        let mut next = unsafe { LLVMGetFirstUse(value) };
        std::iter::from_fn(move || {
            // SAFETY: `next` is a non-null use, checked by `then`.
            (!next.is_null()).then(|| unsafe {
                let user = LLVMGetUser(next);
                next = LLVMGetNextUse(next);
                user
            })
        })
    };
    let is_used_list = |user: LLVMValueRef| {
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch; `GlobalValue::new`
        // runs only once `user` is known to be a GlobalVariable.
        !unsafe { LLVMIsAGlobalVariable(user) }.is_null()
            && matches!(
                unsafe { GlobalValue::new(user) }.get_name().to_bytes(),
                b"llvm.used" | b"llvm.compiler.used"
            )
    };
    let listed = uses(global.as_value_ref()).all(|array| {
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        !unsafe { LLVMIsAConstantArray(array) }.is_null() && uses(array).all(is_used_list)
    });
    if !listed {
        return Err(unsupported(format!(
            "unsupported use of init section global {name}"
        )));
    }
    // SAFETY: `init` is a live constant; `LLVMTypeOf`/`LLVMGetTypeKind` accept any value/type.
    let entries = match unsafe { LLVMGetTypeKind(LLVMTypeOf(init)) } {
        LLVMTypeKind::LLVMPointerTypeKind => vec![init],
        LLVMTypeKind::LLVMArrayTypeKind => {
            // SAFETY: `init` has array type, checked by the match.
            let len = unsafe { LLVMGetArrayLength2(LLVMTypeOf(init)) };
            let len = u32::try_from(len).map_err(|_| anyhow!("malformed {name}"))?;
            (0..len)
                // SAFETY: `init` is a Constant (an initializer), and `index` < its length.
                .map(|index| unsafe { LLVMGetAggregateElement(init, index) })
                .collect()
        }
        _ => vec![std::ptr::null_mut()],
    };
    entries
        .into_iter()
        .map(|entry| {
            // SAFETY: `entry` is live or null; `FunctionValue::new` returns `None` for null or a
            // non-Function.
            let function = unsafe { FunctionValue::new(unwrap_global_alias(entry)) };
            function.filter(|f| f.count_params() == 0).ok_or_else(|| {
                unsupported(format!(
                    "unsupported init section global {name}: expected functions without parameters"
                ))
            })
        })
        .collect()
}

/// The `(priority, function)` entries of an unused `[N x { i32, ptr, ptr }]` structor array.
/// Null functions are skipped, as LLVM does. The third field names a global whose COMDAT the
/// entry depends on; within one module that global is never discarded, so it is ignored.
fn structors(global: GlobalValue<'_>) -> Result<Vec<(u64, FunctionValue<'_>)>> {
    let name = global.get_name().to_string_lossy().into_owned();
    let Some(array) = global.get_initializer().map(|array| array.as_value_ref()) else {
        bail!("malformed {name}");
    };
    // SAFETY: `global` is a live value; `LLVMGetFirstUse` returns null when it has no uses.
    if !unsafe { LLVMGetFirstUse(global.as_value_ref()) }.is_null() {
        return Err(unsupported(format!("unsupported use of {name}")));
    }
    let mut structors = Vec::new();
    // SAFETY: the verifier requires appending linkage, hence array type, for an initialized
    // structor array.
    let len = unsafe { LLVMGetArrayLength2(LLVMTypeOf(array)) };
    let len = u32::try_from(len).map_err(|_| anyhow!("malformed {name}"))?;
    for index in 0..len {
        // The verifier guarantees `{ i32, ptr, ptr }` entries; the priority may be non-constant.
        // SAFETY: `array` is a Constant and `index` < its length; constant aggregate elements
        // in range are non-null.
        let entry = unsafe { LLVMGetAggregateElement(array, index) };
        // SAFETY: `entry` is a `{ i32, ptr, ptr }` constant, so field 0 is a non-null `i32`.
        let priority = unsafe { IntValue::new(LLVMGetAggregateElement(entry, 0)) };
        // SAFETY: `entry` is a constant struct with a field 1.
        let function = unsafe { LLVMGetAggregateElement(entry, 1) };
        let Some(priority) = priority.get_zero_extended_constant() else {
            bail!("malformed {name} entry {index}");
        };
        // SAFETY: `function` is a non-null constant (field 1 of `entry`).
        if unsafe { LLVMIsNull(function) } != 0 {
            continue;
        }
        // SAFETY: `function` is live; `FunctionValue::new` returns `None` for a non-Function.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_init_sections() {
        let kind = |name: &str| section_kind(&std::ffi::CString::new(name).unwrap());
        assert_eq!(kind(".preinit_array"), Some(Section::Init((0, 0))));
        assert_eq!(kind(".init_array.00101"), Some(Section::Init((1, 101))));
        assert_eq!(kind(".init_array"), Some(Section::Init((1, u64::MAX))));
        assert_eq!(kind(".fini_array"), Some(Section::Fini));
        assert_eq!(kind(".fini_array.7"), Some(Section::Fini));
        for name in [
            ".init_array.foo",
            ".init_array.",
            ".init_array.99999999999",
            ".fini_array.x",
            ".preinit_array.1",
            ".ctors",
            ".dtors.65535",
            ".init",
            ".fini",
            "__DATA,__mod_init_func,mod_init_funcs",
            "__DATA,__mod_term_func",
            ".CRT$XCU",
        ] {
            assert_eq!(kind(name), Some(Section::Unsupported), "{name}");
        }
        assert_eq!(kind(".data"), None);
        assert_eq!(kind(".init.text"), None);
    }
}
