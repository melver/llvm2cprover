// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! Symbol discovery for globals, functions, and aggregate tags.
//!
//! Symbol construction happens before final body lowering so later stages can
//! refer to stable function, global, local, and aggregate identifiers. This
//! module also runs the pointer-pointee recovery fixed point that reconstructs
//! typed pointers from opaque LLVM `ptr` values.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use cprover_bindings::MachineModel as GotoMachineModel;
use cprover_bindings::goto_program::{
    Expr, Location, Parameter, Symbol, SymbolTable, SymbolValues, Type,
};
use inkwell::llvm_sys::LLVMTypeKind;
use inkwell::llvm_sys::core::{
    LLVMCountParamTypes, LLVMGetCalledValue, LLVMGetNumArgOperands, LLVMGetNumOperands,
    LLVMGetOperand, LLVMGetParamTypes, LLVMGetReturnType, LLVMGetTypeKind, LLVMIsAConstant,
    LLVMIsAGlobalVariable, LLVMIsAInlineAsm,
};
use inkwell::llvm_sys::prelude::LLVMValueRef;
use inkwell::module::{Linkage, Module};
use inkwell::types::{AsTypeRef, BasicTypeEnum};
use inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, GlobalValue,
    InstructionOpcode, InstructionValue,
};

use crate::contracts::{ContractMap, InlineAsmSite};
use crate::util;
use crate::{StrictFeature, UnsoundFeature, UnsoundOptions};

use super::analysis;
use super::globals::GlobalLowerer;
use super::instructions::InstructionLowerer;
use super::report::ReportCollector;
use super::types::{MemoryUse, TypeLowerer};
use super::{Diagnostic, EH_ACTIVE_SYMBOL, EH_PTR_SYMBOL, EH_SELECTOR_SYMBOL, UnsupportedFeature};

/// Builds an initial GOTO symbol table from parsed LLVM declarations.
///
/// The builder performs three tightly-coupled tasks:
///
/// - recover pointee hints
/// - declare globals, functions, and aggregate tags
/// - hand defined functions off to instruction lowering
#[derive(Debug, Default)]
pub struct SymbolBuilder {
    globals: GlobalLowerer,
    lowerer: TypeLowerer,
}

impl SymbolBuilder {
    /// Discover global and function declarations in one LLVM module.
    ///
    /// Report bookkeeping is discarded unless a recording `ReportCollector` is
    /// supplied; see `SymbolBuilder::build_reporting`.
    pub fn build<'ctx>(
        &mut self,
        module: &Module<'ctx>,
        machine_model: GotoMachineModel,
        contracts: &ContractMap,
        unsound: &UnsoundOptions,
    ) -> Result<SymbolTable> {
        let replacements = BTreeSet::new();
        let enforcements = BTreeSet::new();
        self.build_reporting(
            module,
            machine_model,
            contracts,
            None,
            &replacements,
            &enforcements,
            unsound,
            &BTreeSet::new(),
            None,
            &mut ReportCollector::default(),
        )
    }

    /// Discover declarations while recording translation-report inputs.
    pub(super) fn build_reporting<'ctx>(
        &mut self,
        module: &Module<'ctx>,
        machine_model: GotoMachineModel,
        contracts: &ContractMap,
        cone: Option<&ConeOfInfluence>,
        replacements: &BTreeSet<String>,
        enforcements: &BTreeSet<String>,
        unsound: &UnsoundOptions,
        strict: &BTreeSet<StrictFeature>,
        fp_dispatch: Option<&super::fp_dispatch::FpDispatch>,
        report: &mut ReportCollector,
    ) -> Result<SymbolTable> {
        // Provide the LLVM data layout so the type lowerer can insert explicit
        // struct padding fields.  Without this CBMC computes a sizeof that sums
        // field sizes without alignment gaps and produces wrong bounds checks.
        // This must happen before pointer-hint collection because hint recovery
        // lowers pointee types for `alloca`, GEP, loads, and stores; if a named
        // struct is first interned there without target data, the unpadded tag
        // gets cached and later body lowering reuses the wrong layout.
        let data_layout = module.get_data_layout();
        // An empty string is LLVM's default layout, which the module then uses.
        let data_layout_str = data_layout.as_str().to_str().unwrap_or_default();
        self.lowerer.set_target_data(data_layout_str);
        self.collect_pointer_hints(module, cone)?;
        let mut symbols = SymbolTable::new(machine_model);
        insert_runtime_symbols(&mut symbols);

        for global in module.get_globals() {
            let name = global.get_name().to_string_lossy().into_owned();
            if cone
                .as_ref()
                .is_some_and(|cone| !cone.reachable_globals.contains(&name))
            {
                continue;
            }
            check_extern_weak(&name, global.get_linkage(), unsound, report)?;
            let slots = analysis::pointer_slots(global, self.lowerer.target_data());
            let typ = match slots {
                Some(slots) => Type::void_pointer().array_of(slots),
                None => self
                    .lowerer
                    .lower_memory(global.get_value_type(), MemoryUse::Object)
                    .map_err(|diag| diag.with_symbol(name.clone()))?,
            };
            self.insert_pending_aggregate_symbols(&mut symbols);
            if let Some(seeded) = symbols.lookup(name.as_str()) {
                // CBMC seeds globals such as `__CPROVER_rounding_mode`; a declaration names one.
                // LLVM integers are signless, so any bit-vector integer of the same width matches.
                let mm = symbols.machine_model();
                let width = |t: &Type| t.is_integer().then(|| t.native_width(mm)).flatten();
                let compatible = seeded.typ == typ
                    || (width(&seeded.typ).is_some_and(|w| width(&typ) == Some(w))
                        && seeded.typ.is_c_bool() == typ.is_c_bool());
                let is_variable = name.starts_with("__CPROVER_")
                    && seeded.is_static_lifetime
                    && !seeded.is_type
                    && seeded.is_thread_local == global.is_thread_local();
                if global.is_declaration() && is_variable && compatible {
                    continue;
                }
                bail!("global `{name}` collides with a predeclared runtime symbol");
            }
            // CBMC gives each thread its own copy of a thread-local, set to the initializer.
            let mut symbol = Symbol::static_variable(name.clone(), name, typ, Location::none())
                .with_is_extern(global.is_declaration())
                .with_is_thread_local(global.is_thread_local());
            symbol.set_is_static_const(global.is_constant());
            symbols.insert(symbol);
        }

        for function in module.get_functions() {
            let name = function.get_name().to_string_lossy().into_owned();
            // A modeled intrinsic keeps its declaration so its model's signature is validated. The
            // verifier rejects definitions in the `llvm.` namespace.
            if name.starts_with("llvm.") && contracts.function(&name).is_none() {
                continue;
            }
            if cone
                .as_ref()
                .is_some_and(|cone| !cone.reachable_functions.contains(&name))
            {
                continue;
            }
            check_extern_weak(&name, function.get_linkage(), unsound, report)?;
            let defined = function.count_basic_blocks() != 0;
            if defined
                && super::is_reserved(&name)
                && name != super::structors::GLOBAL_CTORS
                && !super::CBMC_HOOKS.contains(&name.as_str())
            {
                bail!("definition of `{name}` enters a reserved runtime or intrinsic namespace");
            }
            if name == super::OBJECT_UPTO {
                // Calls lower to their first argument, so no symbol exists to take the address of.
                super::validate_direct_call_uses(
                    function.as_value_ref(),
                    &name,
                    cone,
                    || format!("`{name}` does not support invoke"),
                    || format!("`{name}` can only be called directly"),
                )?;
                continue;
            }
            let seeded = symbols
                .lookup(name.as_str())
                .map(|seeded| seeded.typ.clone());
            if let Some(seeded) = &seeded {
                if contracts.is_helper(&name) {
                    // Keeping the builtin would silently discard the compiled helper body that
                    // the manifest binds, so every helper class fails closed here.
                    bail!(
                        "manifest helper function `{name}` collides with a predeclared runtime symbol"
                    );
                }
                // CBMC and `cprover_bindings` seed builtin declarations up front. Keep those
                // canonical symbols instead of trying to re-declare the same name from LLVM IR.
                if !defined {
                    continue;
                }
                if !seeded.is_code() {
                    bail!("function `{name}` collides with a predeclared runtime symbol");
                }
            }
            let typ = self
                .lower_function_symbol(function)
                .map_err(|diag| diag.with_symbol(name.clone()))?;
            self.insert_pending_aggregate_symbols(&mut symbols);
            let symbol = Symbol::function(
                name.clone(),
                typ,
                None,
                name.clone(),
                util::function_location(function),
            )
            .with_is_extern(!defined);
            let Some(seeded) = seeded else {
                symbols.insert(symbol);
                continue;
            };
            // A definition replaces the seeded runtime model, as linking it would. It must keep the
            // model's ABI, which callers outside this module and CBMC's library are built against.
            // LLVM integers carry no signedness, so `i32` matches the model's `int`.
            let mm = symbols.machine_model();
            let compatible = |actual: Option<&Type>, model: Option<&Type>| {
                actual.zip(model).is_some_and(|(actual, model)| {
                    crate::contracts::inject::return_types_are_call_compatible(actual, model, mm)
                })
            };
            let (params, model) = (symbol.typ.parameters(), seeded.parameters());
            let compatible = symbol.typ.is_code()
                && params.map(Vec::len) == model.map(Vec::len)
                && compatible(symbol.typ.return_type(), seeded.return_type())
                && (params
                    .into_iter()
                    .flatten()
                    .zip(model.into_iter().flatten()))
                .all(|(param, model)| compatible(Some(param.typ()), Some(model.typ())));
            if !compatible {
                bail!("definition of `{name}` does not match the signature of its runtime model");
            }
            symbols.replace(|_| true, symbol);
        }

        // Lower global initializers after all global and function symbols are registered so
        // symbol-address initializers (such as function-pointer tables) reuse the exact lowered
        // symbol types from `SymbolTable`.
        for global in module.get_globals() {
            let Some(initializer) = global.get_initializer() else {
                continue;
            };
            let name = global.get_name().to_string_lossy();
            if cone.is_some_and(|cone| !cone.reachable_globals.contains(name.as_ref())) {
                continue;
            }
            let typ = symbols
                .lookup(name.as_ref())
                .expect("declared reachable global")
                .typ
                .clone();
            let expr = self.globals.lower_initializer(
                name.as_ref(),
                initializer,
                &typ,
                &mut self.lowerer,
                &symbols,
                &Location::none(),
            )?;
            self.insert_pending_aggregate_symbols(&mut symbols);
            if let Some(symbol) = symbols.lookup_mut(name.as_ref()) {
                symbol.update(SymbolValues::Expr(expr));
            }
        }

        crate::contracts::inject::validate_contracts(&symbols, contracts)?;
        let replacement_map =
            crate::contracts::inject::prepare_replacements(&mut symbols, contracts, replacements)?;
        crate::contracts::inject::prepare_enforcements(
            &mut symbols,
            contracts,
            enforcements,
            replacements,
        )?;
        // Only `__cxa_throw`, `__cxa_rethrow`, and `resume` (which needs a personality) raise.
        let may_raise = module.get_functions().any(|function| {
            function.has_personality_function()
                || matches!(
                    function.get_name().to_bytes(),
                    b"__cxa_throw" | b"__cxa_rethrow"
                )
        });
        let mut instructions = InstructionLowerer::new(
            contracts,
            &replacement_map,
            unsound,
            strict,
            fp_dispatch,
            report,
            may_raise,
        );
        for function in module.get_functions() {
            let should_lower = match cone {
                Some(cone) => cone
                    .lowered_functions
                    .contains(function.get_name().to_string_lossy().as_ref()),
                None => function.count_basic_blocks() != 0,
            };
            if should_lower {
                instructions.lower_function(
                    function,
                    &mut symbols,
                    &mut self.lowerer,
                    &mut self.globals,
                )?;
            }
        }
        Ok(symbols)
    }

    fn insert_pending_aggregate_symbols(&mut self, symbols: &mut SymbolTable) {
        for symbol in self.lowerer.take_aggregate_symbols() {
            if symbols.lookup(symbol.name).is_none() {
                symbols.insert(symbol);
            }
        }
    }

    fn lower_function_symbol<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
    ) -> std::result::Result<Type, super::Diagnostic> {
        let function_name = function.get_name().to_string_lossy().into_owned();
        if let Some(typ) = self.override_runtime_function_type(function_name.as_str()) {
            return Ok(typ);
        }
        // Inkwell panics converting `metadata` or `token` types to `BasicTypeEnum` /
        // `BasicValueEnum`; inspect raw LLVM type kinds before querying parameters or return type.
        let fn_ty = function.get_type().as_type_ref();
        // SAFETY: `fn_ty` is a live LLVM function type.
        let param_count = unsafe { LLVMCountParamTypes(fn_ty) } as usize;
        let mut raw_types = vec![std::ptr::null_mut(); param_count];
        if param_count > 0 {
            // SAFETY: `raw_types` has room for `param_count` `LLVMTypeRef` entries.
            unsafe { LLVMGetParamTypes(fn_ty, raw_types.as_mut_ptr()) };
        }
        // SAFETY: `fn_ty` is a live LLVM function type.
        raw_types.push(unsafe { LLVMGetReturnType(fn_ty) });
        for raw_ty in raw_types {
            if matches!(
                // SAFETY: `raw_ty` is a live LLVM type from `fn_ty`.
                unsafe { LLVMGetTypeKind(raw_ty) },
                LLVMTypeKind::LLVMMetadataTypeKind | LLVMTypeKind::LLVMTokenTypeKind
            ) {
                return Err(super::Diagnostic::unsupported_type(
                    "unsupported metadata or token signature type",
                ));
            }
        }
        let mut parameters = Vec::with_capacity(param_count);
        let names = util::parameter_base_names(function);
        for ((index, param), base) in function.get_params().into_iter().enumerate().zip(names) {
            let typ = match self.lowerer.lower_param_byval(function, index as u32)? {
                Some(pointee) => pointee.to_pointer(),
                None => self.lowerer.lower_parameter(param)?,
            };
            parameters.push(Parameter::new(
                Some(base.clone()),
                Some(format!("{function_name}::{base}")),
                typ,
            ));
        }
        let return_type = self.lowerer.lower_function_return(function)?;
        if function.get_type().is_var_arg() {
            Ok(Type::variadic_code(parameters, return_type))
        } else {
            Ok(Type::code(parameters, return_type))
        }
    }

    fn override_runtime_function_type(&self, function_name: &str) -> Option<Type> {
        // Opaque-pointer LLVM declarations erase the libc pthread signatures down to `ptr`, but
        // CBMC's built-in pthread library still needs the thread-handle ABI surface to line up.
        // Keep the override as narrow as possible: the thread argument must stay `pthread_t`,
        // while the opaque attribute pointer can remain `void *`.
        match function_name {
            "pthread_create" => {
                let pthread_t = pthread_t_type();
                let pthread_attr_t = Type::union_tag("pthread_attr_t").to_typedef("pthread_attr_t");
                let start_routine = Type::code(
                    vec![anonymous_parameter(Type::void_pointer())],
                    Type::void_pointer(),
                )
                .to_pointer();
                Some(Type::code(
                    vec![
                        anonymous_parameter(pthread_t.to_pointer()),
                        anonymous_parameter(pthread_attr_t.to_pointer()),
                        anonymous_parameter(start_routine),
                        anonymous_parameter(Type::void_pointer()),
                    ],
                    Type::c_int(),
                ))
            }
            "pthread_join" => Some(Type::code(
                vec![
                    anonymous_parameter(pthread_t_type()),
                    anonymous_parameter(Type::void_pointer().to_pointer()),
                ],
                Type::c_int(),
            )),
            _ => None,
        }
    }

    fn collect_pointer_hints<'ctx>(
        &mut self,
        module: &Module<'ctx>,
        cone: Option<&ConeOfInfluence>,
    ) -> Result<()> {
        loop {
            let mut changed = false;
            for function in module.get_functions() {
                if function.count_basic_blocks() == 0 {
                    continue;
                }
                let name = function.get_name().to_string_lossy();
                if cone.is_some_and(|cone| !cone.reachable_functions.contains(name.as_ref())) {
                    continue;
                }
                let fail_on_error =
                    cone.is_none_or(|cone| cone.lowered_functions.contains(name.as_ref()));
                changed |= self.collect_function_pointer_hints(function, fail_on_error)?;
            }
            // Call edges can refine pointer types across functions, so iterate to a fixed point
            // instead of baking a separate global inference data structure.
            if !changed {
                return Ok(());
            }
        }
    }

    fn collect_function_pointer_hints<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        fail_on_error: bool,
    ) -> Result<bool> {
        let mut changed = false;
        for block in function.get_basic_blocks() {
            for instruction in block.get_instructions() {
                match self.collect_instruction_pointer_hints(function, instruction) {
                    Ok(inst_changed) => changed |= inst_changed,
                    Err(error) if fail_on_error => return Err(error),
                    Err(_) => {}
                }
            }
        }
        Ok(changed)
    }

    fn collect_instruction_pointer_hints<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        instruction: InstructionValue<'ctx>,
    ) -> Result<bool> {
        match instruction.get_opcode() {
            InstructionOpcode::Alloca => self.collect_alloca_hint(instruction),
            InstructionOpcode::Load => self.collect_load_hint(instruction),
            InstructionOpcode::Store => self.collect_store_hint(instruction),
            InstructionOpcode::GetElementPtr => self.collect_gep_hint(instruction),
            InstructionOpcode::BitCast | InstructionOpcode::AddrSpaceCast => {
                self.collect_pointer_copy_hint(instruction, 0)
            }
            InstructionOpcode::Select => self.collect_select_hint(instruction),
            InstructionOpcode::Phi => self.collect_phi_hint(function, instruction),
            InstructionOpcode::Call => self.collect_call_hint(function, instruction),
            InstructionOpcode::Return => self.collect_return_hint(function, instruction),
            _ => Ok(false),
        }
    }

    fn collect_alloca_hint<'ctx>(&mut self, instruction: InstructionValue<'ctx>) -> Result<bool> {
        let pointee = self
            .lowerer
            .lower_basic(instruction.get_allocated_type().map_err(|_| {
                super::Diagnostic::unsupported_feature(
                    super::UnsupportedFeature::Instruction,
                    "malformed alloca while recovering pointer types",
                )
            })?)?;
        Ok(self
            .lowerer
            .note_pointer_pointee(instruction.as_value_ref() as usize, pointee))
    }

    fn collect_load_hint<'ctx>(&mut self, instruction: InstructionValue<'ctx>) -> Result<bool> {
        let pointee = self.lowerer.lower_any(instruction.get_type())?;
        let Some(slot) = self.pointer_operand(instruction, 0) else {
            return Ok(false);
        };
        let mut changed = self.note_value_pointee(slot, pointee);
        if !instruction.get_type().is_pointer_type() {
            return Ok(changed);
        }
        // A pointer reloaded from memory points to what was stored there, e.g. through an `-O0`
        // stack slot, so each pointer stored to the same slot gets the reloaded pointee. The
        // reloaded pointer gets the stored pointees only if they are all the slot can hold.
        let load = instruction.as_value_ref() as usize;
        let is_alloca = slot
            .as_instruction_value()
            .is_some_and(|slot| slot.get_opcode() == InstructionOpcode::Alloca);
        if !is_alloca && !self.lowerer.has_pointer_hint(load) {
            // Only the backward direction applies, and there is nothing to propagate.
            return Ok(changed);
        }
        let (stored, sole) = analysis::slot_stores(slot);
        // A non-pointer store, as through a union, can put other bytes in the slot.
        let sole = sole && stored.iter().all(|value| value.is_pointer_value());
        for value in stored.into_iter().filter(|value| value.is_pointer_value()) {
            let value = value.as_value_ref() as usize;
            if sole {
                changed |= self.lowerer.join_pointer_hint(load, value);
            }
            changed |= self.lowerer.join_pointer_hint(value, load);
        }
        Ok(changed)
    }

    fn collect_store_hint<'ctx>(&mut self, instruction: InstructionValue<'ctx>) -> Result<bool> {
        let Some(value) = self.operand_value(instruction, 0) else {
            return Ok(false);
        };
        let pointee = self.lowerer.lower_value(value)?;
        Ok(self
            .pointer_operand(instruction, 1)
            .is_some_and(|ptr| self.note_value_pointee(ptr, pointee)))
    }

    fn collect_gep_hint<'ctx>(&mut self, instruction: InstructionValue<'ctx>) -> Result<bool> {
        let source = instruction.get_gep_source_element_type().map_err(|_| {
            super::Diagnostic::unsupported_feature(
                super::UnsupportedFeature::Instruction,
                "malformed getelementptr while recovering pointer types",
            )
        })?;
        let source_type = self.lowerer.lower_basic(source)?;
        let mut changed = self
            .pointer_operand(instruction, 0)
            .is_some_and(|base| self.note_value_pointee(base, source_type.clone()));
        let pointee = self.resolve_gep_pointee(instruction, source)?;
        changed |= self.note_instruction_pointee(instruction, pointee);
        Ok(changed)
    }

    fn collect_pointer_copy_hint<'ctx>(
        &mut self,
        instruction: InstructionValue<'ctx>,
        operand_index: u32,
    ) -> Result<bool> {
        Ok(self
            .operand_value(instruction, operand_index)
            .is_some_and(|value| {
                self.lowerer.join_pointer_hint(
                    instruction.as_value_ref() as usize,
                    value.as_value_ref() as usize,
                )
            }))
    }

    fn collect_select_hint<'ctx>(&mut self, instruction: InstructionValue<'ctx>) -> Result<bool> {
        let mut changed = false;
        for operand_index in [1_u32, 2_u32] {
            changed |= self.collect_pointer_copy_hint(instruction, operand_index)?;
        }
        Ok(changed)
    }

    fn collect_phi_hint<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        instruction: InstructionValue<'ctx>,
    ) -> Result<bool> {
        let function_name = function.get_name().to_string_lossy().into_owned();
        let phi = inkwell::values::PhiValue::try_from(instruction).map_err(|_| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!("invalid PHI wrapper in {function_name}"),
            )
            .with_symbol(function_name.clone())
        })?;
        let mut changed = false;
        for (incoming, _) in phi.get_incomings() {
            changed |= self.lowerer.join_pointer_hint(
                instruction.as_value_ref() as usize,
                incoming.as_value_ref() as usize,
            );
        }
        Ok(changed)
    }

    fn collect_call_hint<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        instruction: InstructionValue<'ctx>,
    ) -> Result<bool> {
        let call = CallSiteValue::try_from(instruction).map_err(|_| {
            let function_name = function.get_name().to_string_lossy().into_owned();
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("invalid call wrapper in {function_name}"),
            )
            .with_symbol(function_name)
        })?;
        let Some(callee) = super::direct_callee(instruction) else {
            return Ok(false);
        };
        if callee.get_name().to_bytes() == super::OBJECT_UPTO.as_bytes() {
            let pointer_width =
                u64::from(self.lowerer.target_data().get_pointer_byte_size(None)) * 8;
            let size = super::object_upto_size(instruction, pointer_width)?;
            let pointee = Type::array_of(Type::unsigned_int(8_u32), size);
            return Ok(self.note_instruction_pointee(instruction, pointee));
        }
        if callee.count_basic_blocks() == 0 {
            return Ok(false);
        }

        let mut changed = false;
        for index in 0..call.count_arguments() {
            let Some(arg) = self.pointer_operand(instruction, index) else {
                continue;
            };
            let Some(param) = callee.get_nth_param(index) else {
                break;
            };
            changed |= self
                .lowerer
                .join_pointer_hint(arg.as_value_ref() as usize, param.as_value_ref() as usize);
        }

        if instruction.get_type().is_pointer_type() {
            changed |= self.lowerer.join_pointer_hint_from_return(
                instruction.as_value_ref() as usize,
                callee.as_value_ref() as usize,
            );
        }

        Ok(changed)
    }

    fn collect_return_hint<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        instruction: InstructionValue<'ctx>,
    ) -> Result<bool> {
        if !function
            .get_type()
            .get_return_type()
            .is_some_and(|typ| typ.is_pointer_type())
        {
            return Ok(false);
        }
        let Some(value) = self.operand_value(instruction, 0) else {
            return Ok(false);
        };
        Ok(self.lowerer.join_function_return_hint(
            function.as_value_ref() as usize,
            value.as_value_ref() as usize,
        ))
    }

    fn operand_value<'ctx>(
        &self,
        instruction: InstructionValue<'ctx>,
        index: u32,
    ) -> Option<BasicValueEnum<'ctx>> {
        instruction
            .get_operand(index)
            .and_then(|operand| operand.value())
    }

    fn pointer_operand<'ctx>(
        &self,
        instruction: InstructionValue<'ctx>,
        index: u32,
    ) -> Option<BasicValueEnum<'ctx>> {
        self.operand_value(instruction, index)
            .filter(|value| value.get_type().is_pointer_type())
    }

    fn note_value_pointee<'ctx>(&mut self, value: BasicValueEnum<'ctx>, pointee: Type) -> bool {
        self.lowerer
            .note_pointer_pointee(value.as_value_ref() as usize, pointee)
    }

    fn note_instruction_pointee<'ctx>(
        &mut self,
        instruction: InstructionValue<'ctx>,
        pointee: Type,
    ) -> bool {
        self.lowerer
            .note_pointer_pointee(instruction.as_value_ref() as usize, pointee)
    }

    fn resolve_gep_pointee<'ctx>(
        &mut self,
        instruction: InstructionValue<'ctx>,
        mut current: BasicTypeEnum<'ctx>,
    ) -> Result<Type> {
        // This runs before aggregate tags are inserted into the symbol table, so follow the LLVM
        // types directly instead of trying to peel GOTO struct tags back open.
        for position in 1..instruction.get_num_operands() {
            if position == 1 {
                continue;
            }
            if current.is_struct_type() {
                let Some(index) = instruction
                    .get_operand(position)
                    .and_then(|operand| operand.value())
                    .and_then(Self::constant_usize)
                else {
                    break;
                };
                let fields = current.into_struct_type().get_field_types();
                let Some(field_type) = fields.get(index).copied() else {
                    break;
                };
                current = field_type;
                continue;
            }
            current = match current {
                BasicTypeEnum::ArrayType(typ) => typ.get_element_type(),
                BasicTypeEnum::VectorType(typ) => typ.get_element_type(),
                _ => break,
            };
        }
        self.lowerer.lower_basic(current).map_err(Into::into)
    }

    fn constant_usize<'ctx>(value: BasicValueEnum<'ctx>) -> Option<usize> {
        match value {
            BasicValueEnum::IntValue(value) => value
                .get_zero_extended_constant()
                .map(|value| value as usize),
            _ => None,
        }
    }
}

/// Reachable symbol and body sets computed from `--entry` and `--enforce-contract` roots.
#[derive(Debug)]
pub(super) struct ConeOfInfluence {
    /// Functions whose symbol declarations belong in [`SymbolTable`].
    pub(super) reachable_functions: BTreeSet<String>,
    /// Defined functions whose LLVM basic blocks are lowered into GOTO bodies.
    pub(super) lowered_functions: BTreeSet<String>,
    /// Functions referenced in non-direct-call positions within the cone of influence.
    pub(super) address_taken_functions: BTreeSet<String>,
    /// Globals whose declarations and initializers belong in [`SymbolTable`].
    pub(super) reachable_globals: BTreeSet<String>,
}

impl ConeOfInfluence {
    pub(super) fn compute<'ctx>(
        module: &Module<'ctx>,
        contracts: &ContractMap,
        entry: &BTreeSet<String>,
        replacements: &BTreeSet<String>,
        enforcements: &BTreeSet<String>,
    ) -> Result<Self> {
        let mut functions = BTreeMap::new();
        for function in module.get_functions() {
            let name = function.get_name().to_string_lossy().into_owned();
            functions.insert(name, function);
        }
        for name in entry {
            let is_defined = functions
                .get(name)
                .is_some_and(|function| function.count_basic_blocks() != 0);
            if !is_defined && !enforcements.contains(name) {
                bail!("entry function `{name}` is not defined");
            }
        }
        let mut globals = BTreeMap::new();
        for global in module.get_globals() {
            let name = global.get_name().to_string_lossy().into_owned();
            globals.insert(name, global);
        }

        let mut builder = ConeBuilder {
            functions,
            globals,
            contracts,
            entry,
            replacements,
            enforcements,
            reachable_functions: BTreeSet::new(),
            lowered_functions: BTreeSet::new(),
            address_taken_functions: BTreeSet::new(),
            reachable_globals: BTreeSet::new(),
            body_worklist: Vec::new(),
            global_worklist: Vec::new(),
        };
        for name in entry.union(enforcements) {
            builder.mark_function_reachable(name);
        }
        // CBMC calls these hooks itself, so no call in the module reaches them.
        for name in super::CBMC_HOOKS {
            if builder
                .functions
                .get(name)
                .is_some_and(|function| function.count_basic_blocks() != 0)
            {
                builder.mark_function_reachable(name);
            }
        }
        while !builder.body_worklist.is_empty() || !builder.global_worklist.is_empty() {
            while let Some(name) = builder.body_worklist.pop() {
                if let Some(&function) = builder.functions.get(&name) {
                    builder.visit_function_body(&name, function);
                }
            }
            while let Some(name) = builder.global_worklist.pop() {
                if let Some(&global) = builder.globals.get(&name)
                    && let Some(initializer) = global.get_initializer()
                {
                    builder.visit_constant_value(initializer.as_value_ref());
                }
            }
        }

        Ok(Self {
            reachable_functions: builder.reachable_functions,
            lowered_functions: builder.lowered_functions,
            address_taken_functions: builder.address_taken_functions,
            reachable_globals: builder.reachable_globals,
        })
    }
}

struct ConeBuilder<'a, 'ctx> {
    functions: BTreeMap<String, FunctionValue<'ctx>>,
    globals: BTreeMap<String, GlobalValue<'ctx>>,
    contracts: &'a ContractMap,
    entry: &'a BTreeSet<String>,
    replacements: &'a BTreeSet<String>,
    enforcements: &'a BTreeSet<String>,
    reachable_functions: BTreeSet<String>,
    lowered_functions: BTreeSet<String>,
    address_taken_functions: BTreeSet<String>,
    reachable_globals: BTreeSet<String>,
    body_worklist: Vec<String>,
    global_worklist: Vec<String>,
}

impl<'ctx> ConeBuilder<'_, 'ctx> {
    fn should_skip_body(&self, name: &str) -> bool {
        let is_root = self.entry.contains(name) || self.enforcements.contains(name);
        let is_replaced_or_modeled = self.replacements.contains(name)
            || self
                .contracts
                .function(name)
                .is_some_and(|contract| contract.model.is_some());
        !is_root && !self.address_taken_functions.contains(name) && is_replaced_or_modeled
    }

    fn mark_function_reachable(&mut self, name: &str) {
        if self.reachable_functions.insert(name.to_owned())
            && let Some(contract) = self.contracts.function(name)
        {
            for helper in contract.helpers() {
                self.mark_function_reachable(helper);
            }
        }
        if !self.should_skip_body(name)
            && self
                .functions
                .get(name)
                .is_some_and(|function| function.count_basic_blocks() != 0)
            && self.lowered_functions.insert(name.to_owned())
        {
            self.body_worklist.push(name.to_owned());
        }
    }

    fn mark_function_address_taken(&mut self, name: &str) {
        if name.starts_with("llvm.") {
            return;
        }
        self.address_taken_functions.insert(name.to_owned());
        self.mark_function_reachable(name);
    }

    fn mark_global_reachable(&mut self, name: &str) {
        if self.reachable_globals.insert(name.to_owned()) {
            self.global_worklist.push(name.to_owned());
        }
    }

    fn visit_constant_value(&mut self, raw: LLVMValueRef) {
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if raw.is_null() || unsafe { LLVMIsAConstant(raw) }.is_null() {
            return;
        }
        let raw = super::unwrap_global_alias(raw);
        if raw.is_null() {
            return;
        }
        // SAFETY: `FunctionValue::new` returns `None` for null or non-function values.
        if let Some(function) = unsafe { FunctionValue::new(raw) } {
            let name = function.get_name().to_string_lossy().into_owned();
            self.mark_function_address_taken(&name);
            return;
        }
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if unsafe { !LLVMIsAGlobalVariable(raw).is_null() } {
            // SAFETY: `raw` is a non-null global variable, i.e. a `GlobalValue`.
            let global = unsafe { GlobalValue::new(raw) };
            let name = global.get_name().to_string_lossy().into_owned();
            self.mark_global_reachable(&name);
            return;
        }
        // SAFETY: `raw` is a `Constant`, hence a `User`.
        let operand_count = unsafe { LLVMGetNumOperands(raw) };
        debug_assert!(operand_count >= 0);
        for index in 0..operand_count as u32 {
            // SAFETY: `index` < the operand count of `raw`.
            self.visit_constant_value(unsafe { LLVMGetOperand(raw, index) });
        }
    }

    fn visit_function_body(&mut self, function_name: &str, function: FunctionValue<'ctx>) {
        for block in function.get_basic_blocks() {
            for instruction in block.get_instructions() {
                let opcode = instruction.get_opcode();
                let raw_inst = instruction.as_value_ref();
                if matches!(
                    opcode,
                    InstructionOpcode::Call | InstructionOpcode::Invoke | InstructionOpcode::CallBr
                ) {
                    // SAFETY: `raw_inst` is a call/invoke/callbr, i.e. a `CallBase`.
                    let raw_callee = unsafe { LLVMGetCalledValue(raw_inst) };
                    // SAFETY: `raw_inst` is a `CallBase`, as above.
                    let arg_count = unsafe { LLVMGetNumArgOperands(raw_inst) };
                    // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
                    if unsafe { !LLVMIsAInlineAsm(raw_callee).is_null() } {
                        if self.contracts.has_inline_asm_models()
                            && let Ok(metadata) = super::asm_manifest::decode_inline_asm(raw_callee)
                        {
                            let site = InlineAsmSite {
                                asm: &metadata.asm,
                                constraints: &metadata.constraints,
                                dialect: metadata.dialect,
                                side_effects: metadata.side_effects,
                                align_stack: metadata.align_stack,
                                function: function_name,
                            };
                            if let Some(mapping) = self.contracts.inline_asm_model(&site) {
                                self.mark_function_reachable(&mapping.model);
                            }
                        }
                    } else if matches!(opcode, InstructionOpcode::Call | InstructionOpcode::Invoke)
                        && let Some(callee) = super::direct_callee(instruction)
                    {
                        let callee_name = callee.get_name().to_string_lossy();
                        if opcode == InstructionOpcode::Call
                            && super::is_metadata_noop_intrinsic(&callee_name)
                        {
                            continue;
                        }
                        self.mark_function_reachable(&callee_name);
                        // As `lower_runtime_call` picks it: the first defined runtime callee.
                        if let Some(&runtime) =
                            super::runtime_callees(&callee_name).iter().find(|&&name| {
                                self.functions
                                    .get(name)
                                    .is_some_and(|function| function.count_basic_blocks() != 0)
                            })
                        {
                            self.mark_function_reachable(runtime);
                        }
                    } else {
                        self.visit_constant_value(raw_callee);
                    }
                    for index in 0..arg_count {
                        // SAFETY: Arguments are the leading operands, so `index` < operand count.
                        self.visit_constant_value(unsafe { LLVMGetOperand(raw_inst, index) });
                    }
                } else {
                    // SAFETY: Every instruction is a `User`.
                    let operand_count = unsafe { LLVMGetNumOperands(raw_inst) };
                    debug_assert!(operand_count >= 0);
                    for index in 0..operand_count as u32 {
                        // SAFETY: `index` < the operand count of `raw_inst`.
                        self.visit_constant_value(unsafe { LLVMGetOperand(raw_inst, index) });
                    }
                }
            }
        }
    }
}

/// Fail closed on an `extern_weak` symbol unless `--unsound=extern-weak` assumes it is linked:
/// an unresolved one is null, but its CBMC object never is.
fn check_extern_weak(
    name: &str,
    linkage: Linkage,
    unsound: &UnsoundOptions,
    report: &mut ReportCollector,
) -> Result<()> {
    if linkage != Linkage::ExternalWeak {
        return Ok(());
    }
    if !unsound.contains(UnsoundFeature::ExternWeak) {
        return Err(Diagnostic::unsupported_feature(
            UnsupportedFeature::Instruction,
            format!(
                "unsupported LLVM feature: extern_weak `{name}` may resolve to null \
                 (--unsound=extern-weak assumes it is linked)"
            ),
        )
        .with_symbol(name.to_owned())
        .into());
    }
    report.approximation(
        UnsoundFeature::ExternWeak,
        &format!("extern_weak `{name}`"),
        None,
        &Location::none(),
    );
    Ok(())
}

fn anonymous_parameter(typ: Type) -> Parameter {
    Parameter::new::<String>(None, None, typ)
}

fn pthread_t_type() -> Type {
    Type::c_size_t().to_typedef("pthread_t")
}

pub(super) fn insert_runtime_symbols(symbols: &mut SymbolTable) {
    for name in ["__CPROVER_deallocated", "__CPROVER_memory_leak"] {
        if symbols.lookup(name).is_none() {
            // CBMC's own C front-end seeds these pointers before library instrumentation runs.
            // LLVM-originated GOTO lacks that path, so we add the same globals explicitly.
            let typ = Type::void_pointer();
            let mut symbol = Symbol::static_variable(name, name, typ.clone(), Location::none());
            symbol.update(SymbolValues::Expr(typ.null()));
            symbols.insert(symbol);
        }
    }
    if let Some(dead_object) = symbols.lookup_mut("__CPROVER_dead_object") {
        // `cprover_bindings` seeds `__CPROVER_dead_object` as an uninitialized `extern` symbol.
        // Initialize it to null so CBMC's pointer checks do not treat it as an unconstrained nondet.
        dead_object.is_extern = false;
        dead_object.update(SymbolValues::Expr(Type::void_pointer().null()));
    }
    if symbols.lookup("pthread_t").is_none() {
        let width = symbols.machine_model().pointer_width;
        symbols.insert(Symbol::typedef(
            "pthread_t",
            "pthread_t",
            Type::unsigned_int(width).to_typedef("pthread_t"),
            Location::none(),
        ));
    }
    if symbols.lookup("tag-pthread_attr_t").is_none() {
        // CBMC only needs the opaque tag name to merge our declaration with its pthread model;
        // the built-in library supplies the concrete layout when it links its own definition.
        symbols.insert(Symbol::incomplete_union(
            "pthread_attr_t",
            "union pthread_attr_t",
        ));
    }
    if symbols.lookup("pthread_attr_t").is_none() {
        symbols.insert(Symbol::typedef(
            "pthread_attr_t",
            "pthread_attr_t",
            Type::union_tag("pthread_attr_t").to_typedef("pthread_attr_t"),
            Location::none(),
        ));
    }
    insert_eh_runtime_symbol(symbols, EH_ACTIVE_SYMBOL, Type::bool(), Expr::bool_false());
    insert_eh_runtime_symbol(
        symbols,
        EH_PTR_SYMBOL,
        Type::void_pointer(),
        Type::void_pointer().null(),
    );
    insert_eh_runtime_symbol(
        symbols,
        EH_SELECTOR_SYMBOL,
        Type::c_int(),
        Expr::int_constant(0, Type::c_int()),
    );
}

fn insert_eh_runtime_symbol(symbols: &mut SymbolTable, name: &str, typ: Type, init: Expr) {
    if symbols.lookup(name).is_some() {
        return;
    }
    // The narrow EH model keeps one in-flight exception record per thread. Global hidden state is
    // enough for the current subset and gives `throw`/`invoke` a shared rendezvous across calls.
    let mut symbol =
        Symbol::static_variable(name, name, typ, Location::none()).with_is_thread_local(true);
    symbol.update(SymbolValues::Expr(init));
    symbols.insert(symbol);
}

/// Functions without a lowered body (declarations, callees cut by a model or pruned from the
/// cone) still name their parameters in their code type. CBMC passes that walk every function
/// signature (e.g. goto-instrument's flow-insensitive value sets) look those names up, so give
/// them symbols, as goto-cc does for declarations.
pub(super) fn add_missing_parameter_symbols(symbols: &mut SymbolTable) {
    let functions: Vec<_> = symbols
        .iter()
        .filter_map(|(name, symbol)| {
            symbol
                .typ
                .parameters()
                .map(|_| (name.to_owned(), symbol.typ.clone(), symbol.location))
        })
        .collect();
    for (function, typ, location) in functions {
        util::ensure_function_parameters(symbols, function, &typ, location);
    }
}

#[cfg(test)]
pub(super) mod test_util {
    //! Builds symbol tables from inline IR for unit tests here and of lowering
    //! (`instructions/tests.rs`), which runs inside `SymbolBuilder`.
    use super::*;
    use inkwell::context::Context;
    use inkwell::memory_buffer::MemoryBuffer;

    // Keep the IR fixture inline in each test; these helpers only remove the repeated
    // parse/build boilerplate so the assertion stays the focal point.
    pub fn parse_module<'ctx>(context: &'ctx Context, ir: &[u8]) -> Module<'ctx> {
        let buffer = MemoryBuffer::create_from_memory_range_copy(ir, "symbols");
        context
            .create_module_from_ir(buffer)
            .expect("failed to parse test IR")
    }

    pub fn build_symbols(module: &Module<'_>) -> SymbolTable {
        build_symbols_with_config(module, false)
    }

    pub fn unsound_options(all: bool) -> crate::UnsoundOptions {
        if all {
            crate::UnsoundOptions::all()
        } else {
            crate::UnsoundOptions::default()
        }
    }

    pub fn build_symbols_with_config(module: &Module<'_>, unsound: bool) -> SymbolTable {
        let unsound = unsound_options(unsound);
        SymbolBuilder::default()
            .build(
                module,
                crate::util::resolve_machine_model(module, crate::MachineModel::Auto)
                    .expect("failed to resolve machine model"),
                &ContractMap::default(),
                &unsound,
            )
            .expect("failed to build symbol table")
    }

    pub fn build_symbols_from_ir(ir: &[u8]) -> SymbolTable {
        let context = Context::create();
        let module = parse_module(&context, ir);
        build_symbols(&module)
    }

    pub fn build_symbols_result_from_ir(ir: &[u8]) -> Result<SymbolTable> {
        build_symbols_result_with_config_from_ir(ir, false)
    }

    pub fn build_symbols_result_with_config_from_ir(
        ir: &[u8],
        unsound: bool,
    ) -> Result<SymbolTable> {
        let context = Context::create();
        let module = parse_module(&context, ir);
        let unsound = unsound_options(unsound);
        SymbolBuilder::default().build(
            &module,
            crate::util::resolve_machine_model(&module, crate::MachineModel::Auto)
                .expect("failed to resolve machine model"),
            &ContractMap::default(),
            &unsound,
        )
    }

    pub fn expr_value<'a>(
        symbols: &'a SymbolTable,
        name: &str,
    ) -> &'a cprover_bindings::goto_program::Expr {
        let symbol = symbols.lookup(name).expect("missing symbol");
        match &symbol.value {
            SymbolValues::Expr(expr) => expr,
            value => panic!("expected expression initializer, got {value:?}"),
        }
    }

    pub fn stmt_debug(symbols: &SymbolTable, name: &str) -> String {
        let symbol = symbols.lookup(name).expect("missing function");
        match &symbol.value {
            SymbolValues::Stmt(body) => format!("{body:?}"),
            value => panic!("expected statement body, got {value:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::*;
    use super::*;
    use inkwell::context::Context;

    #[test]
    fn builds_symbols_for_functions_and_globals() {
        let context = Context::create();
        let module = context.create_module("symbols");
        module.add_global(context.i32_type(), None, "g");
        module.add_function("f", context.void_type().fn_type(&[], false), None);

        let symbols = build_symbols(&module);

        assert!(symbols.lookup("g").is_some());
        assert!(symbols.lookup("f").is_some());
    }

    #[test]
    fn seeds_cprover_deallocated_runtime_symbol() {
        let context = Context::create();
        let module = context.create_module("symbols");

        let symbols = build_symbols(&module);

        let dealloc = symbols
            .lookup("__CPROVER_deallocated")
            .expect("missing deallocated");
        assert!(!dealloc.is_extern);
        assert!(matches!(dealloc.value, SymbolValues::Expr(_)));
    }

    #[test]
    fn seeds_cprover_dead_object_runtime_symbol() {
        let context = Context::create();
        let module = context.create_module("symbols");

        let symbols = build_symbols(&module);

        let dead_object = symbols
            .lookup("__CPROVER_dead_object")
            .expect("missing dead object");
        assert!(!dead_object.is_extern);
        assert!(matches!(dead_object.value, SymbolValues::Expr(_)));
    }

    #[test]
    fn propagates_function_debug_location() {
        let symbols = build_symbols_from_ir(
            br#"
            define dso_local i32 @f(i32 %x) !dbg !10 {
            entry:
              %tmp = add i32 %x, 1, !dbg !18
              ret i32 %tmp, !dbg !19
            }

            !llvm.dbg.cu = !{!0}
            !llvm.module.flags = !{!2, !3}
            !0 = distinct !DICompileUnit(language: DW_LANG_C11, file: !1, producer: "clang", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)
            !1 = !DIFile(filename: "/tmp/f.c", directory: "")
            !2 = !{i32 7, !"Dwarf Version", i32 5}
            !3 = !{i32 2, !"Debug Info Version", i32 3}
            !10 = distinct !DISubprogram(name: "f", scope: !1, file: !1, line: 3, type: !12, scopeLine: 3, spFlags: DISPFlagDefinition, unit: !0)
            !12 = !DISubroutineType(types: !13)
            !13 = !{!14, !14}
            !14 = !DIBasicType(name: "int", size: 32, encoding: DW_ATE_signed)
            !18 = !DILocation(line: 4, column: 10, scope: !10)
            !19 = !DILocation(line: 5, column: 3, scope: !10)
        "#,
        );

        let function = symbols.lookup("f").expect("function symbol");
        assert_eq!(function.location.filename().as_deref(), Some("/tmp/f.c"));
        assert_eq!(function.location.start_line(), Some(4));
    }

    #[test]
    fn names_function_type_parameters() {
        let symbols = build_symbols_from_ir(
            br#"
            define i32 @f(i32 %x, i32 %y) {
            entry:
              %sum = add i32 %x, %y
              ret i32 %sum
            }
        "#,
        );

        let function = symbols.lookup("f").expect("function symbol");
        let params = function.typ.parameters().expect("code parameters");
        assert_eq!(
            params[0].identifier().map(|id| id.to_string()).as_deref(),
            Some("f::x")
        );
        assert_eq!(
            params[1].identifier().map(|id| id.to_string()).as_deref(),
            Some("f::y")
        );
    }

    #[test]
    fn skips_duplicate_cprover_builtin_declarations() {
        let symbols = build_symbols_from_ir(
            br#"
            declare void @__CPROVER_assume(i1)
            define i32 @main() {
            entry:
              call void @__CPROVER_assume(i1 true)
              ret i32 0
            }
        "#,
        );

        assert!(symbols.lookup("__CPROVER_assume").is_some());
        assert!(symbols.lookup("main").is_some());
    }

    #[test]
    fn rejects_inline_asm_model_colliding_with_predeclared_symbol() {
        let context = Context::create();
        let module = parse_module(
            &context,
            br#"
            define i32 @abort(i32 %value) {
            entry:
              ret i32 %value
            }
        "#,
        );
        let contracts = crate::contracts::parse_contracts(
            r#"
            [[inline_asm]]
            asm = "opaque"
            constraints = "=r,r"
            dialect = "att"
            side_effects = true
            align_stack = false
            model = "abort"
        "#,
        )
        .expect("failed to parse inline asm model");
        let error = SymbolBuilder::default()
            .build(
                &module,
                crate::util::resolve_machine_model(&module, crate::MachineModel::Auto)
                    .expect("failed to resolve machine model"),
                &contracts,
                &crate::UnsoundOptions::default(),
            )
            .expect_err("runtime symbol collision must fail closed");

        assert!(
            error
                .to_string()
                .contains("collides with a predeclared runtime symbol")
        );
    }

    #[test]
    fn lowers_global_integer_initializer() {
        let context = Context::create();
        let module = context.create_module("symbols");
        let global = module.add_global(context.i32_type(), None, "g");
        global.set_initializer(&context.i32_type().const_int(7, false));

        let symbols = build_symbols(&module);
        assert_eq!(
            expr_value(&symbols, "g")
                .int_constant_value()
                .expect("constant"),
            7.into()
        );
    }

    #[test]
    fn lowers_pointer_initializer_to_global_symbol() {
        let symbols = build_symbols_from_ir(
            br#"
            @g = global i32 7
            @p = global ptr @g
        "#,
        );

        assert!(format!("{:?}", expr_value(&symbols, "p")).contains("g"));
    }

    #[test]
    fn types_zeroed_byte_table_of_pointers_as_pointer_array() {
        let symbols = build_symbols_from_ir(
            br#"
            target datalayout = "e-m:e-i64:64-n8:16:32:64-S128"
            @t = internal global [16 x i8] zeroinitializer

            define ptr @f(ptr %p) {
              store ptr %p, ptr getelementptr (i8, ptr @t, i64 8)
              %v = load ptr, ptr @t
              ret ptr %v
            }
        "#,
        );

        let typ = &symbols.lookup("t").expect("@t").typ;
        assert_eq!(typ.len(), Some(2));
        assert!(typ.base_type().is_some_and(Type::is_pointer), "{typ:?}");
        assert!(format!("{:?}", expr_value(&symbols, "t")).contains("Array"));
    }

    #[test]
    fn lowers_pointer_initializer_to_function_symbol() {
        let symbols = build_symbols_from_ir(
            br#"
            @fp = global ptr @f

            define void @f(ptr %p) {
            entry:
              store i64 0, ptr %p, align 8
              ret void
            }
        "#,
        );

        use cprover_bindings::goto_program::ExprValue;

        let f_type = &symbols.lookup("f").expect("function symbol f").typ;
        let fp_init = expr_value(&symbols, "fp");
        let ExprValue::Typecast(address) = fp_init.value() else {
            panic!("expected typecast around function address, got {fp_init:?}");
        };
        let ExprValue::AddressOf(target) = address.value() else {
            panic!("expected address_of function symbol, got {address:?}");
        };
        assert_eq!(target.typ(), f_type);
    }

    #[test]
    fn lowers_constant_gep_string_initializer() {
        let symbols = build_symbols_from_ir(
            br#"
            @str = private unnamed_addr constant [4 x i8] c"abc\00"
            @ps = global ptr getelementptr inbounds ([4 x i8], ptr @str, i64 0, i64 0)
        "#,
        );

        assert!(format!("{:?}", expr_value(&symbols, "ps")).contains("str"));
    }

    #[test]
    fn lowers_non_string_array_initializer() {
        let symbols = build_symbols_from_ir(
            br#"
            @arr = global [2 x i32] [i32 1, i32 2]
        "#,
        );

        let debug = format!("{:?}", expr_value(&symbols, "arr"));
        assert!(debug.contains("IntConstant(1)"));
        assert!(debug.contains("IntConstant(2)"));
    }

    #[test]
    fn lowers_constant_integer_expression_initializer() {
        let symbols = build_symbols_from_ir(
            br#"
            @g = global i32 add (i32 1, i32 2)
            @h = global i16 trunc (i32 258 to i16)
        "#,
        );

        assert_eq!(
            expr_value(&symbols, "g")
                .int_constant_value()
                .expect("constant-folded add result"),
            3.into()
        );
        assert_eq!(
            expr_value(&symbols, "h").typ(),
            &cprover_bindings::goto_program::Type::unsigned_int(16_u32)
        );
    }

    #[test]
    fn lowers_inttoptr_pointer_expression_with_symbol_context() {
        let symbols = build_symbols_from_ir(
            br#"
            @g = global ptr inttoptr (i64 1 to ptr)
        "#,
        );

        let debug = format!("{:?}", expr_value(&symbols, "g"));
        assert!(debug.contains("Typecast"));
    }

    #[test]
    fn lowers_float_global_initializer() {
        let symbols = build_symbols_from_ir(
            br#"
            @g = global double 3.25
        "#,
        );

        let debug = format!("{:?}", expr_value(&symbols, "g"));
        assert!(debug.contains("DoubleConstant(3.25"));
    }

    #[test]
    fn recovers_parameter_pointee_from_load() {
        let symbols = build_symbols_from_ir(
            br#"
            define i32 @f(ptr %p) {
            entry:
              %x = load i32, ptr %p, align 4
              ret i32 %x
            }
        "#,
        );

        let function = symbols.lookup("f").expect("function symbol");
        let params = function.typ.parameters().expect("code parameters");
        assert_eq!(
            params[0].typ().base_type(),
            Some(&Type::unsigned_int(32_u32))
        );
    }

    #[test]
    fn propagates_pointer_pointees_through_direct_calls() {
        let symbols = build_symbols_from_ir(
            br#"
            define void @callee(ptr %p) {
            entry:
              store i32 1, ptr %p, align 4
              ret void
            }

            define void @caller(ptr %q) {
            entry:
              call void @callee(ptr %q)
              ret void
            }
        "#,
        );

        let function = symbols.lookup("caller").expect("caller symbol");
        let params = function.typ.parameters().expect("code parameters");
        assert_eq!(
            params[0].typ().base_type(),
            Some(&Type::unsigned_int(32_u32))
        );
    }

    #[test]
    fn recovers_pointer_results_for_alloca_and_gep() {
        let symbols = build_symbols_from_ir(
            br#"
            %pair = type { i32, i32 }

            define ptr @f(ptr %p) {
            entry:
              %slot = alloca i32, align 4
              %field = getelementptr %pair, ptr %p, i64 0, i32 1
              ret ptr %field
            }
        "#,
        );

        let slot = symbols
            .iter()
            .find_map(|(_, symbol)| {
                (symbol.name.to_string().starts_with("f::alloca")
                    && symbol.typ == Type::unsigned_int(32_u32))
                .then_some(symbol)
            })
            .expect("alloca slot");
        let debug = stmt_debug(&symbols, "f");
        let function = symbols.lookup("f").expect("function symbol");
        assert!(slot.is_auxiliary);
        assert!(symbols.lookup("f::field").is_none());
        assert!(debug.contains("Member"));
        assert!(debug.contains("AddressOf"));
        assert_eq!(
            function.typ.return_type().and_then(Type::base_type),
            Some(&Type::unsigned_int(32_u32))
        );
    }

    fn build_symbols_with_entry<'ctx>(
        module: &Module<'ctx>,
        contracts: &ContractMap,
        entry: &BTreeSet<String>,
    ) -> Result<SymbolTable> {
        let empty = BTreeSet::new();
        let cone = ConeOfInfluence::compute(module, contracts, entry, &empty, &empty)?;
        let contracts = contracts.scoped_to(&cone.reachable_functions, &empty, &empty);
        SymbolBuilder::default().build_reporting(
            module,
            crate::util::resolve_machine_model(module, crate::MachineModel::Auto)
                .expect("failed to resolve machine model"),
            &contracts,
            Some(&cone),
            &empty,
            &empty,
            &UnsoundOptions::default(),
            &BTreeSet::new(),
            None,
            &mut ReportCollector::default(),
        )
    }

    #[test]
    fn entry_prunes_unreachable_functions_globals_and_unsupported_bodies() {
        let context = Context::create();
        let module = parse_module(
            &context,
            br#"
            @used_global = global i32 7
            @indirect_global = global ptr @used_global
            @.str.unused = private unnamed_addr constant [4 x i8] c"bad\00"
            @alloc_unused = private unnamed_addr constant [4 x i8] c"pan\00"

            declare i32 @used_extern(i32)
            declare i32 @unused_extern(i32)

            define i32 @reachable_leaf() {
            entry:
              %ptr = load ptr, ptr @indirect_global
              %val = load i32, ptr %ptr
              %res = call i32 @used_extern(i32 %val)
              ret i32 %res
            }

            define i32 @main() {
            entry:
              %v = call i32 @reachable_leaf()
              ret i32 %v
            }

            define void @unreachable_bad() {
            entry:
              %p = getelementptr [4 x i8], ptr @.str.unused, i64 0, i64 0
              %q = getelementptr [4 x i8], ptr @alloc_unused, i64 0, i64 0
              call void asm sideeffect "ud2", ""()
              %bad = call i32 @unused_extern(i32 0)
              ret void
            }
        "#,
        );

        let entry = BTreeSet::from(["main".to_owned()]);
        let symbols = build_symbols_with_entry(&module, &ContractMap::default(), &entry)
            .expect("unreachable unsupported body should be skipped");

        assert!(symbols.lookup("main").is_some());
        assert!(symbols.lookup("reachable_leaf").is_some());
        assert!(symbols.lookup("used_extern").is_some());
        assert!(symbols.lookup("used_global").is_some());
        assert!(symbols.lookup("indirect_global").is_some());

        assert!(symbols.lookup("unreachable_bad").is_none());
        assert!(symbols.lookup("unused_extern").is_none());
        assert!(symbols.lookup(".str.unused").is_none());
        assert!(symbols.lookup("alloc_unused").is_none());
    }

    #[test]
    fn entry_bypasses_modeled_and_replaced_callee_bodies_unless_root_or_address_taken() {
        let context = Context::create();
        let module = parse_module(
            &context,
            br#"
            @skipped_global = global i32 99
            @kept_global = global i32 1

            define void @subtree_behind_modeled() {
            entry:
              store i32 0, ptr @skipped_global
              call void asm sideeffect "ud2", ""()
              ret void
            }

            define ptr @modeled_callee(ptr %p) {
            entry:
              %bad = alloca <vscale x 4 x i32>
              call void @subtree_behind_modeled()
              %gep = getelementptr i32, ptr %p, i64 0
              ret ptr %gep
            }

            define ptr @model_for_callee(ptr %p) {
            entry:
              %gep = getelementptr i32, ptr %p, i64 0
              ret ptr %gep
            }

            define i32 @address_taken_modeled(i32 %x) {
            entry:
              %g = load i32, ptr @kept_global
              %sum = add i32 %x, %g
              ret i32 %sum
            }

            define i32 @model_for_address_taken(i32 %x) {
            entry:
              ret i32 %x
            }

            define i32 @main(ptr %p) {
            entry:
              %r = call ptr @modeled_callee(ptr %p)
              %fn_ptr = select i1 true, ptr @address_taken_modeled, ptr @address_taken_modeled
              %Direct = call i32 @address_taken_modeled(i32 5)
              %Indirect = call i32 %fn_ptr(i32 %Direct)
              ret i32 %Indirect
            }
        "#,
        );

        let contracts = crate::contracts::parse_contracts(
            r#"
            [functions.modeled_callee]
            model = "model_for_callee"

            [functions.address_taken_modeled]
            model = "model_for_address_taken"

            [functions.unrelated_contract_target]
            model = "missing_unrelated_helper"
        "#,
        )
        .expect("contracts should parse");

        let entry = BTreeSet::from(["main".to_owned()]);
        let symbols = build_symbols_with_entry(&module, &contracts, &entry)
            .expect("entry translation with model bypass should succeed");

        let modeled = symbols
            .lookup("modeled_callee")
            .expect("modeled callee declaration must remain in symbol table");
        assert!(!modeled.is_extern);
        assert!(modeled.value.is_none());
        assert!(
            symbols
                .lookup("model_for_callee")
                .is_some_and(|s| !s.value.is_none())
        );
        assert!(symbols.lookup("subtree_behind_modeled").is_none());
        assert!(symbols.lookup("skipped_global").is_none());

        let addr_taken = symbols
            .lookup("address_taken_modeled")
            .expect("address-taken function must be present");
        assert!(!addr_taken.value.is_none());
        assert!(symbols.lookup("kept_global").is_some());
    }

    #[test]
    fn entry_rejects_undefined_or_missing_entry_function() {
        let context = Context::create();
        let module = parse_module(
            &context,
            br#"
            declare void @decl_only()
            define void @defined_fn() {
            entry:
              ret void
            }
        "#,
        );

        for bad_entry in ["missing_fn", "decl_only"] {
            let entry = BTreeSet::from([bad_entry.to_owned()]);
            let err = build_symbols_with_entry(&module, &ContractMap::default(), &entry)
                .expect_err("undefined entry must fail closed");
            assert!(
                err.to_string()
                    .contains(&format!("entry function `{bad_entry}` is not defined")),
                "{err}"
            );
        }
    }

    #[test]
    fn adds_parameter_symbols_for_bodiless_functions() {
        let mut symbols = build_symbols_from_ir(
            br#"
            source_filename = "/tmp/ext_decl.c"

            declare i32 @ext(i32)

            define i32 @f(i32 %x) {
            entry:
              %r = call i32 @ext(i32 %x)
              ret i32 %r
            }
        "#,
        );
        let nameless_param = cprover_bindings::goto_program::Parameter::new(
            None::<cprover_bindings::InternedString>,
            Some("anon::arg0".into()),
            Type::signed_int(32),
        );
        let ext_loc = symbols.lookup("ext").expect("ext declaration").location;
        symbols.insert(
            Symbol::function(
                "anon",
                Type::code(vec![nameless_param], Type::empty()),
                None,
                "anon",
                ext_loc,
            )
            .with_is_extern(true),
        );

        assert!(symbols.lookup("ext::arg0").is_none());
        assert!(symbols.lookup("anon::arg0").is_none());
        add_missing_parameter_symbols(&mut symbols);
        let param = symbols
            .lookup("ext::arg0")
            .expect("parameter symbol for declaration");
        assert!(param.is_parameter);
        assert!(!param.is_thread_local);
        assert_eq!(
            param.location.filename().as_deref(),
            Some("/tmp/ext_decl.c")
        );
        assert_eq!(symbols.lookup_parameters("ext").map(Vec::len), Some(1));
        assert_eq!(symbols.lookup_parameters("f").map(Vec::len), Some(1));

        let anon_param = symbols
            .lookup("anon::arg0")
            .expect("parameter symbol without base_name");
        assert!(anon_param.is_parameter);
        assert!(!anon_param.is_thread_local);
        assert_eq!(anon_param.base_name, Some("anon::arg0".into()));
        assert_eq!(
            anon_param.location.filename().as_deref(),
            Some("/tmp/ext_decl.c")
        );
        assert_eq!(symbols.lookup_parameters("anon").map(Vec::len), Some(1));
    }
}
