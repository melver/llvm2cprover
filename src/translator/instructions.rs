// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! LLVM instruction lowering into GOTO function bodies.
//!
//! This module owns actual executable lowering:
//!
//! - SSA values become declared temporaries
//! - PHI nodes are lowered on predecessor edges
//! - basic blocks become labeled GOTO blocks
//! - ordinary contracts are injected at call sites, while explicitly selected calls redirect
//!   to internal replacement functions synthesized from the compiled helpers
//! - exactly matched inline assembly redirects to defined compiled model functions;
//!   modeled `callbr` executes the model once and nondeterministically follows one
//!   of its declared successor edges
//!
//! Unsupported instructions fail where they are encountered, which keeps
//! diagnostics specific and avoids a second feature-classification pass.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::Result;
use cprover_bindings::InternedString;
use cprover_bindings::goto_program::{
    BuiltinFn, Expr, ExprValue, Location, Stmt, StmtBody, SwitchCase, Symbol, SymbolTable, Type,
    arithmetic_overflow_result_type,
};
use inkwell::AtomicRMWBinOp;
use inkwell::FloatPredicate;
use inkwell::IntPredicate;
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::basic_block::BasicBlock;
use inkwell::llvm_sys::LLVMTypeKind;
use inkwell::llvm_sys::core::{
    LLVMCountBasicBlocks, LLVMGetCalledFunctionType, LLVMGetCalledValue, LLVMGetClause,
    LLVMGetExact, LLVMGetGlobalParent, LLVMGetICmpSameSign, LLVMGetIsDisjoint, LLVMGetMaskValue,
    LLVMGetNNeg, LLVMGetNSW, LLVMGetNUW, LLVMGetNamedFunction, LLVMGetNormalDest,
    LLVMGetNumArgOperands, LLVMGetNumClauses, LLVMGetNumOperandBundles, LLVMGetNumSuccessors,
    LLVMGetOperand, LLVMGetSuccessor, LLVMGetSwitchCaseValue, LLVMGetTypeKind, LLVMGetUnwindDest,
    LLVMIsAConstantDataSequential, LLVMIsAConstantExpr, LLVMIsAGlobalVariable, LLVMIsAInlineAsm,
    LLVMIsCleanup, LLVMIsUndef, LLVMTypeOf,
};
use inkwell::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMValueRef};
use inkwell::types::{AnyType, AnyTypeEnum, BasicTypeEnum, FunctionType};
use inkwell::values::{
    AnyValue, AsValueRef, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, GlobalValue,
    InstructionOpcode, InstructionValue, PhiValue,
};
use num::bigint::BigInt;

use super::analysis;
use super::fp_dispatch::FpDispatch;
use super::globals::GlobalLowerer;
use super::report::ReportCollector;
use super::types::{MemoryUse, TypeLowerer};
use super::{Diagnostic, EH_ACTIVE_SYMBOL, EH_PTR_SYMBOL, EH_SELECTOR_SYMBOL, UnsupportedFeature};
use crate::contracts::inject::ReplacementMap;
use crate::contracts::{ContractMap, FunctionContract, InlineAsmSite};
use crate::util;
use crate::{StrictFeature, UnsoundFeature, UnsoundOptions};

/// Lowers supported LLVM function bodies into GOTO statements.
///
/// The lowerer is shared across functions but all per-function state lives in
/// the internal `FunctionLowerer`.
#[derive(Debug)]
pub struct InstructionLowerer<'a> {
    contracts: &'a ContractMap,
    replacements: &'a ReplacementMap,
    unsound: &'a UnsoundOptions,
    strict: &'a BTreeSet<StrictFeature>,
    fp_dispatch: Option<&'a FpDispatch>,
    report: &'a mut ReportCollector,
    /// Whether the module has an EH construct that can raise an exception.
    may_raise: bool,
}

impl<'a> InstructionLowerer<'a> {
    /// Create an instruction lowerer with the active contract map.
    pub(crate) fn new(
        contracts: &'a ContractMap,
        replacements: &'a ReplacementMap,
        unsound: &'a UnsoundOptions,
        strict: &'a BTreeSet<StrictFeature>,
        fp_dispatch: Option<&'a FpDispatch>,
        report: &'a mut ReportCollector,
        may_raise: bool,
    ) -> Self {
        Self {
            contracts,
            replacements,
            unsound,
            strict,
            fp_dispatch,
            report,
            may_raise,
        }
    }

    /// Lower one defined LLVM function and attach its body to the symbol table.
    pub fn lower_function<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        symbols: &mut SymbolTable,
        types: &mut TypeLowerer,
        globals: &mut GlobalLowerer,
    ) -> Result<()> {
        FunctionLowerer::new(
            function,
            symbols,
            types,
            globals,
            self.contracts,
            self.replacements,
            self.unsound,
            self.strict,
            self.fp_dispatch,
            self.report,
            self.may_raise,
        )
        .lower()
    }
}

#[derive(Debug)]
struct FunctionLowerer<'a, 'ctx, 'c> {
    function: FunctionValue<'ctx>,
    function_name: String,
    symbols: &'a mut SymbolTable,
    types: &'a mut TypeLowerer,
    globals: &'a mut GlobalLowerer,
    contracts: &'c ContractMap,
    replacements: &'c ReplacementMap,
    unsound: &'c UnsoundOptions,
    strict: &'c BTreeSet<StrictFeature>,
    fp_dispatch: Option<&'c FpDispatch>,
    report: &'c mut ReportCollector,
    may_raise: bool,
    suppress_contracts: bool,
    block_labels: HashMap<BasicBlock<'ctx>, String>,
    current_block: Option<BasicBlock<'ctx>>,
    values: HashMap<usize, Expr>,
    aggregates: HashMap<usize, Vec<Expr>>,
    prologue: Vec<Stmt>,
    next_tmp: usize,
    /// Fresh `poison` locals handed out by [`Self::poison`], declared before the instruction
    /// whose lowering uses them.
    poison: RefCell<Vec<(String, Type)>>,
    /// Assertions that poison-generating flags hold under `--strict=poison-flags`, emitted after
    /// the instruction whose lowering checks them.
    poison_flags: RefCell<Vec<(Expr, &'static str)>>,
    /// Whether `--unsound=poison-flags` dropped a flag in this function, reported once.
    dropped_poison_flags: Cell<bool>,
    /// Number of `poison` locals created in this function, for unique names.
    poison_count: Cell<usize>,
    /// The object of each `alloca` lowered so far, for `stackrestore` to kill and
    /// `lifetime.start` to havoc.
    alloca_slots: HashMap<usize, Expr>,
    /// Loop headers from [`analysis::lowering_order`], for [`analysis::may_wrap`].
    loop_headers: HashSet<LLVMBasicBlockRef>,
}

impl<'a, 'ctx, 'c> FunctionLowerer<'a, 'ctx, 'c> {
    fn new(
        function: FunctionValue<'ctx>,
        symbols: &'a mut SymbolTable,
        types: &'a mut TypeLowerer,
        globals: &'a mut GlobalLowerer,
        contracts: &'c ContractMap,
        replacements: &'c ReplacementMap,
        unsound: &'c UnsoundOptions,
        strict: &'c BTreeSet<StrictFeature>,
        fp_dispatch: Option<&'c FpDispatch>,
        report: &'c mut ReportCollector,
        may_raise: bool,
    ) -> Self {
        let function_name = function.get_name().to_string_lossy().into_owned();
        Self {
            function,
            // Contract helpers are lowered as ordinary functions, but their bodies must not be
            // wrapped in further contract checks or model substitution.
            suppress_contracts: contracts.is_helper(function_name.as_str()),
            function_name,
            symbols,
            types,
            globals,
            contracts,
            replacements,
            unsound,
            strict,
            fp_dispatch,
            report,
            may_raise,
            block_labels: HashMap::new(),
            current_block: None,
            values: HashMap::new(),
            aggregates: HashMap::new(),
            prologue: Vec::new(),
            next_tmp: 0,
            poison: RefCell::new(Vec::new()),
            poison_flags: RefCell::new(Vec::new()),
            dropped_poison_flags: Cell::new(false),
            poison_count: Cell::new(0),
            alloca_slots: HashMap::new(),
            loop_headers: HashSet::new(),
        }
    }

    /// The internal symbol a direct call to `callee_name` is redirected to, if any.
    ///
    /// Contract helpers are compiled as ordinary code, so a helper that calls its own target
    /// must not recursively re-enter the replacement it implements.
    fn replacement_symbol(&self, callee_name: &str) -> Option<&'c str> {
        if self.suppress_contracts {
            return None;
        }
        self.replacements.get(callee_name).map(String::as_str)
    }

    fn lower(mut self) -> Result<()> {
        self.declare_parameters()?;
        let all_blocks = self.function.get_basic_blocks();
        if all_blocks.is_empty() {
            return Ok(());
        }
        // `init_block_labels` and `declare_phi_results` are order-independent;
        // use the plain IR list so every block gets a label even if unreachable.
        self.init_block_labels(&all_blocks);
        self.declare_phi_results()?;

        // Lower blocks in RPO so that every SSA definition is available before
        // phi_edge_assignments tries to reference it on a successor edge.
        let blocks;
        (blocks, self.loop_headers) = analysis::lowering_order(self.function);
        let mut body = Vec::new();
        for block in blocks {
            body.extend(self.lower_basic_block(block)?);
        }
        // Many SSA temps and hidden locals are only discovered while lowering instructions, so
        // collect the prologue after visiting every block. Otherwise recursive calls reuse one
        // symbol object instead of getting a fresh DECL per activation record.
        let mut prologue = std::mem::take(&mut self.prologue);
        // `poison` from lowering outside an instruction (none is expected) lives per call.
        let end = prologue.len();
        self.declare_poison(&mut prologue, end, self.function_location());
        prologue.extend(body);
        if self.dropped_poison_flags.get() {
            self.report.approximation(
                UnsoundFeature::PoisonFlags,
                "poison-generating flags",
                Some(&self.function_name),
                &self.function_location(),
            );
        }

        self.symbols.update_fn_declaration_with_definition(
            self.function_name.clone(),
            Stmt::block(prologue, self.function_location()),
        );
        Ok(())
    }

    fn init_block_labels(&mut self, blocks: &[BasicBlock<'ctx>]) {
        for (index, block) in blocks.iter().copied().enumerate() {
            let name = block.get_name().to_string_lossy();
            let suffix = if name.is_empty() {
                format!("bb{index}")
            } else {
                format!("bb{index}_{}", util::sanitize_name(name.as_ref()))
            };
            self.block_labels.insert(
                block,
                format!("{}::{}", util::sanitize_name(&self.function_name), suffix),
            );
        }
    }

    /// Lower `block` into a labeled `Stmt::block`, split at the declaration of each dynamic
    /// `alloca`: that declaration goes in the function's scope instead, because goto-convert
    /// kills a block's declarations when control leaves it, while LLVM frees a dynamic `alloca`
    /// only at `stackrestore` or return. (Static ones are declared in the prologue.)
    fn lower_basic_block(&mut self, block: BasicBlock<'ctx>) -> Result<Vec<Stmt>> {
        self.current_block = Some(block);
        let mut body = Vec::new();
        for instruction in block.get_instructions() {
            let start = body.len();
            self.lower_instruction(instruction, &mut body)?;
            self.declare_poison(&mut body, start, self.instruction_location(instruction));
        }
        self.current_block = None;
        let loc = self.block_location(block);
        let label = self.block_label(block)?;
        let symbol = |expr: &Expr| match expr.value() {
            ExprValue::Symbol { identifier } => Some(*identifier),
            _ => None,
        };
        let vla_id = |stmt: &Stmt| match stmt.body() {
            StmtBody::Decl { lhs, .. } if matches!(lhs.typ(), Type::VariableArray { .. }) => {
                symbol(lhs)
            }
            _ => None,
        };
        if !body.iter().any(|stmt| vla_id(stmt).is_some()) {
            return Ok(vec![Stmt::block(body, loc).with_label(label)]);
        }
        // A VLA whose `stackrestore` is in this block stays in it: hoisting it would only make
        // CBMC's goto-convert add declaration hops for the jumps past it.
        let restored: HashSet<_> = (body.iter())
            .filter_map(|stmt| match stmt.body() {
                StmtBody::Dead(local) => symbol(local),
                _ => None,
            })
            .collect();
        let is_vla_decl = |stmt: &Stmt| vla_id(stmt).is_some_and(|id| !restored.contains(&id));
        let close = |stmts: &mut Vec<Stmt>, part: Vec<Stmt>| {
            let mut part = Stmt::block(part, loc);
            if stmts.is_empty() {
                part = part.with_label(label);
            }
            stmts.push(part);
        };
        let mut stmts = Vec::new();
        let mut part = Vec::new();
        for stmt in body {
            if is_vla_decl(&stmt) {
                close(&mut stmts, std::mem::take(&mut part));
                stmts.push(stmt);
            } else {
                part.push(stmt);
            }
        }
        close(&mut stmts, part);
        Ok(stmts)
    }

    fn declare_phi_results(&mut self) -> Result<()> {
        for block in self.function.get_basic_blocks() {
            for instruction in block.get_instructions() {
                if instruction.get_opcode() != InstructionOpcode::Phi {
                    break;
                }
                self.declare_instruction_result(instruction)?;
            }
        }
        Ok(())
    }

    fn declare_parameters(&mut self) -> Result<()> {
        let loc = self.function_location();
        let names = util::parameter_base_names(self.function);
        for ((index, param), base) in self
            .function
            .get_params()
            .into_iter()
            .enumerate()
            .zip(names)
        {
            let byval_type = self
                .types
                .lower_param_byval(self.function, index as u32)
                .map_err(|diag| diag.with_symbol(self.function_name.clone()))?;
            let typ = match &byval_type {
                Some(pointee) => pointee.clone().to_pointer(),
                None => self.types.lower_parameter(param)?,
            };
            self.insert_pending_aggregate_symbols();
            let (expr, _) = self.insert_local_symbol(&base, typ, true, false, loc);
            if let Some(byval_type) = byval_type {
                // LLVM `byval(T)` passes a callee-owned copy of `*param` while keeping the formal
                // parameter pointer in the function signature.
                let copy = self.declare_hidden_local("byval", byval_type, loc);
                self.prologue
                    .push(Stmt::assign(copy.clone(), expr.dereference(), loc));
                self.values.insert(
                    param.as_value_ref() as usize,
                    copy.address_of().with_location(loc),
                );
            } else {
                self.values.insert(param.as_value_ref() as usize, expr);
            }
        }
        Ok(())
    }

    fn lower_instruction(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        // Fast-math flags make some results poison (`nnan`, `ninf`) or allow non-IEEE ones.
        if instruction
            .get_fast_math_flags()
            .is_ok_and(|flags| !flags.is_empty())
        {
            if !self.unsound.contains(UnsoundFeature::FastMath) {
                return Err(Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    "unsupported LLVM feature: fast-math flags \
                     (--unsound=fast-math verifies the IEEE result)",
                )
                .with_symbol(self.function_name.clone())
                .with_location(loc)
                .into());
            }
            self.report.approximation(
                UnsoundFeature::FastMath,
                "fast-math flags",
                Some(&self.function_name),
                &loc,
            );
        }
        match instruction.get_opcode() {
            InstructionOpcode::Phi => Ok(()),
            InstructionOpcode::Add
            | InstructionOpcode::Sub
            | InstructionOpcode::Mul
            | InstructionOpcode::UDiv
            | InstructionOpcode::SDiv
            | InstructionOpcode::URem
            | InstructionOpcode::SRem
            | InstructionOpcode::FAdd
            | InstructionOpcode::FSub
            | InstructionOpcode::FMul
            | InstructionOpcode::FDiv
            | InstructionOpcode::FRem
            | InstructionOpcode::And
            | InstructionOpcode::Or
            | InstructionOpcode::Xor
            | InstructionOpcode::Shl
            | InstructionOpcode::LShr
            | InstructionOpcode::AShr => self.lower_binary_op(instruction, body),
            InstructionOpcode::ICmp => self.lower_icmp(instruction, body),
            InstructionOpcode::FCmp => self.lower_fcmp(instruction, body),
            InstructionOpcode::FNeg => self.lower_fneg(instruction, body),
            InstructionOpcode::Alloca => self.lower_alloca(instruction, body),
            InstructionOpcode::Load => self.lower_load(instruction, body),
            InstructionOpcode::Store => self.lower_store(instruction, body),
            InstructionOpcode::GetElementPtr => self.lower_gep(instruction, body),
            InstructionOpcode::UncondBr | InstructionOpcode::CondBr => {
                self.lower_branch(instruction, body)
            }
            InstructionOpcode::Switch => self.lower_switch(instruction, body),
            InstructionOpcode::ZExt
            | InstructionOpcode::SExt
            | InstructionOpcode::Trunc
            | InstructionOpcode::BitCast
            | InstructionOpcode::PtrToInt
            | InstructionOpcode::PtrToAddr
            | InstructionOpcode::IntToPtr
            | InstructionOpcode::AddrSpaceCast
            | InstructionOpcode::FPExt
            | InstructionOpcode::FPTrunc
            | InstructionOpcode::FPToSI
            | InstructionOpcode::FPToUI
            | InstructionOpcode::SIToFP
            | InstructionOpcode::UIToFP => self.lower_cast(instruction, body),
            InstructionOpcode::Freeze => self.lower_freeze(instruction, body),
            InstructionOpcode::Select => self.lower_select(instruction, body),
            InstructionOpcode::Return => self.lower_return(instruction, body),
            InstructionOpcode::Call => self.lower_call(instruction, body),
            InstructionOpcode::CallBr => self.lower_callbr(instruction, body),
            InstructionOpcode::Invoke => self.lower_invoke(instruction, body),
            InstructionOpcode::LandingPad => self.lower_landingpad(instruction, body),
            InstructionOpcode::Resume => self.lower_resume(instruction, body),
            InstructionOpcode::InsertElement => self.lower_insertelement(instruction, body),
            InstructionOpcode::ExtractElement => self.lower_extractelement(instruction, body),
            InstructionOpcode::ShuffleVector => self.lower_shufflevector(instruction, body),
            // CBMC's default memory model is sequentially consistent, where a fence orders nothing
            // further; under a weak model (`--mm`) dropping it only adds behaviors. Ordered atomic
            // accesses are not fenced either, so emitting fences here alone would not make weak
            // models precise.
            InstructionOpcode::Fence => Ok(()),
            InstructionOpcode::AtomicRMW => self.lower_atomic_rmw(instruction, body),
            InstructionOpcode::AtomicCmpXchg => self.lower_atomic_cmpxchg(instruction, body),
            InstructionOpcode::ExtractValue => self.lower_extractvalue(instruction, body),
            InstructionOpcode::InsertValue => self.lower_insertvalue(instruction, body),
            InstructionOpcode::Unreachable => {
                let loc = self.instruction_location(instruction);
                body.push(Stmt::assert_false("unreachable", "llvm.unreachable", loc));
                // `unreachable` is a terminator without successors. GOTO code falls through to
                // the next block in layout order, so end the path explicitly; otherwise the
                // (possibly infeasible) path continues with state it never set up.
                body.push(Stmt::assume(Expr::bool_false(), loc));
                Ok(())
            }
            opcode => Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "unsupported LLVM instruction {:?} in function {}",
                    opcode, self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into()),
        }
    }

    fn lower_binary_op(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let lhs = self.lower_operand(instruction, 0)?;
        let rhs = self.lower_operand(instruction, 1)?;
        let result = self.declare_instruction_result(instruction)?;
        let target = result.typ().clone();
        let opcode = instruction.get_opcode();
        let (nsw, nuw) = match opcode {
            InstructionOpcode::Add
            | InstructionOpcode::Sub
            | InstructionOpcode::Mul
            // SAFETY: add/sub/mul/shl are `OverflowingBinaryOperator`s, as `LLVMGetN{S,U}W` need.
            | InstructionOpcode::Shl => unsafe {
                let value = instruction.as_value_ref();
                (LLVMGetNSW(value) != 0, LLVMGetNUW(value) != 0)
            },
            _ => (false, false),
        };
        // Integer promotion makes most C `nsw` provably non-wrapping; check only the rest.
        let (may_nsw, may_nuw) = if nsw || nuw {
            analysis::may_wrap(instruction, &self.loop_headers)
        } else {
            (false, false)
        };
        let (nsw, nuw) = (nsw && may_nsw, nuw && may_nuw);
        // SAFETY: `LLVMGetExact` runs only on udiv/sdiv/lshr/ashr, all `PossiblyExactOperator`s.
        let exact = matches!(
            opcode,
            InstructionOpcode::UDiv
                | InstructionOpcode::SDiv
                | InstructionOpcode::LShr
                | InstructionOpcode::AShr
        ) && unsafe { LLVMGetExact(instruction.as_value_ref()) != 0 };
        // SAFETY: `LLVMGetIsDisjoint` runs only on `or`, a `PossiblyDisjointInst`.
        let disjoint = opcode == InstructionOpcode::Or
            && unsafe { LLVMGetIsDisjoint(instruction.as_value_ref()) != 0 };
        let value = match opcode {
            InstructionOpcode::Add
            | InstructionOpcode::Sub
            | InstructionOpcode::Mul
            | InstructionOpcode::UDiv
            | InstructionOpcode::URem
            | InstructionOpcode::SDiv
            | InstructionOpcode::SRem
            | InstructionOpcode::Or => {
                let (lhs, rhs) = (lhs.cast_to(target.clone()), rhs.cast_to(target.clone()));
                let signed = matches!(opcode, InstructionOpcode::SDiv | InstructionOpcode::SRem);
                let arith = |opcode, lhs: Expr, rhs: Expr| -> Result<Expr> {
                    if !matches!(opcode, InstructionOpcode::SDiv | InstructionOpcode::SRem) {
                        let value = Self::int_arith(opcode, lhs.clone(), rhs.clone());
                        return self.poison_on_wrap(opcode, nsw, nuw, lhs, rhs, value);
                    }
                    let typ = lhs.typ().clone();
                    let (lhs, rhs) = (self.signed_view(lhs)?, self.signed_view(rhs)?);
                    Ok(if opcode == InstructionOpcode::SDiv {
                        lhs.div(rhs)
                    } else {
                        lhs.rem(rhs)
                    }
                    .cast_to(typ))
                };
                // An `exact` division with a remainder and a `disjoint` `or` of operands sharing
                // a set bit are `poison`.
                let arith = |lhs: Expr, rhs: Expr| -> Result<Expr> {
                    let value = arith(opcode, lhs.clone(), rhs.clone())?;
                    let (lost, message) = match opcode {
                        InstructionOpcode::UDiv if exact => {
                            (InstructionOpcode::URem, "udiv exact with a remainder")
                        }
                        InstructionOpcode::SDiv if exact => {
                            (InstructionOpcode::SRem, "sdiv exact with a remainder")
                        }
                        InstructionOpcode::Or if disjoint => {
                            (InstructionOpcode::And, "or disjoint with a common set bit")
                        }
                        _ => return Ok(value),
                    };
                    let lost = arith(lost, lhs, rhs)?;
                    Ok(self.poison_if(self.poison_flag(Some(lost), Some(message)), value))
                };
                // GOTO cannot cast a vector as a whole to a 1-bit (`<N x i1>`) or signed lane
                // type, and overflow predicates are scalar, so go lane by lane.
                if let Some(lane) = target.base_type().filter(|_| target.is_vector())
                    && (signed || nsw || nuw || exact || disjoint || lane.is_c_bool())
                {
                    self.map_lanes(&target, |i| {
                        arith(
                            self.aggregate_component(lhs.clone(), i)?,
                            self.aggregate_component(rhs.clone(), i)?,
                        )
                    })?
                } else {
                    arith(lhs, rhs)?
                }
            }
            InstructionOpcode::FAdd => lhs
                .cast_to(target.clone())
                .plus(rhs.cast_to(target.clone())),
            InstructionOpcode::FSub => lhs.cast_to(target.clone()).sub(rhs.cast_to(target.clone())),
            InstructionOpcode::FMul => lhs.cast_to(target.clone()).mul(rhs.cast_to(target.clone())),
            InstructionOpcode::FDiv => lhs.cast_to(target.clone()).div(rhs.cast_to(target.clone())),
            InstructionOpcode::FRem => lhs.cast_to(target.clone()).rem(rhs.cast_to(target.clone())),
            InstructionOpcode::And => lhs
                .cast_to(target.clone())
                .bitand(rhs.cast_to(target.clone())),
            InstructionOpcode::Xor => lhs
                .cast_to(target.clone())
                .bitxor(rhs.cast_to(target.clone())),
            InstructionOpcode::Shl | InstructionOpcode::LShr | InstructionOpcode::AShr => {
                let shift = |lhs, rhs, target| {
                    self.lower_scalar_shift_value(opcode, nsw, nuw, exact, lhs, rhs, target)
                };
                match target.base_type() {
                    Some(lane) if target.is_vector() => self.map_lanes(&target, |i| {
                        shift(
                            self.aggregate_component(lhs.clone(), i)?,
                            self.aggregate_component(rhs.clone(), i)?,
                            lane.clone(),
                        )
                    })?,
                    _ => shift(lhs, rhs, target)?,
                }
            }
            _ => unreachable!("binary opcode dispatched incorrectly"),
        };
        body.push(Stmt::assign(result, value, loc));
        Ok(())
    }

    /// Replace `value`, the wrapping result of `lhs opcode rhs`, by nondet where an `nsw`/`nuw`
    /// flag makes it `poison`: when the operation wraps in the signed/unsigned interpretation.
    ///
    /// Like other `poison`, this is not immediate UB (at `-O2`, clang hoists `mul nsw` above the
    /// guard that discards its result), so lowering it to an assertion would raise false alarms.
    fn poison_on_wrap(
        &self,
        opcode: InstructionOpcode,
        nsw: bool,
        nuw: bool,
        lhs: Expr,
        rhs: Expr,
        value: Expr,
    ) -> Result<Expr> {
        let mut wraps: Option<Expr> = None;
        for signed in [true, false]
            .into_iter()
            .filter(|&s| if s { nsw } else { nuw })
        {
            let int = self.int_type(lhs.typ(), signed)?;
            let (l, r) = (lhs.clone().cast_to(int.clone()), rhs.clone().cast_to(int));
            let wrap = match opcode {
                InstructionOpcode::Add => l.add_overflow_p(r),
                InstructionOpcode::Sub => l.sub_overflow_p(r),
                InstructionOpcode::Mul => l.mul_overflow_p(r),
                // `shl` wraps iff shifting `value` back does not recover `lhs` (with the sign bit
                // for `nsw`); `value` itself was shifted unsigned, so no signed `<<` is checked.
                InstructionOpcode::Shl => {
                    let back = value.clone().cast_to(l.typ().clone());
                    let back = if signed { back.ashr(r) } else { back.lshr(r) };
                    back.neq(l)
                }
                _ => unreachable!("only add/sub/mul/shl carry nsw/nuw"),
            };
            wraps = Some(match wraps {
                Some(wraps) => wraps.or(wrap),
                None => wrap,
            });
        }
        Ok(self.poison_if(self.poison_flag(wraps, None), value))
    }

    /// Integer `add`/`sub`/`mul`/`udiv`/`urem`/`and`/`or` on two scalars (or non-`i1` vectors) of
    /// one type.
    ///
    /// `i1` lowers to `c_bool`, on which CBMC silently ignores arithmetic operators. Compute it in
    /// a 1-bit unsigned type instead so results wrap mod 2 and division by zero stays checked.
    fn int_arith(opcode: InstructionOpcode, lhs: Expr, rhs: Expr) -> Expr {
        let typ = lhs.typ().clone();
        let arith = if typ.is_c_bool() {
            Type::unsigned_int(1_u32)
        } else {
            typ.clone()
        };
        let (lhs, rhs) = (lhs.cast_to(arith.clone()), rhs.cast_to(arith));
        match opcode {
            InstructionOpcode::Add => lhs.plus(rhs),
            InstructionOpcode::Sub => lhs.sub(rhs),
            InstructionOpcode::Mul => lhs.mul(rhs),
            InstructionOpcode::UDiv => lhs.div(rhs),
            InstructionOpcode::URem => lhs.rem(rhs),
            InstructionOpcode::And => lhs.bitand(rhs),
            InstructionOpcode::Or => lhs.bitor(rhs),
            _ => unreachable!("not an integer arithmetic opcode"),
        }
        .cast_to(typ)
    }

    /// Lower an integer shift (`shl`, `lshr`, `ashr`) of one scalar or vector lane.
    ///
    /// In LLVM IR, a shift count `>=` the operand bit width produces `poison`, not immediate UB,
    /// so optimizer passes routinely hoist shifts out of their `< width` guards and select over
    /// the result. Guard the shift with `(rhs < width) ? (lhs op clamped_rhs) : nondet` (clamping
    /// `clamped_rhs` inside the taken arm so CBMC's eager `--undefined-shift-check` does not
    /// fault on the untaken expression) to match how literal `poison` is lowered. An `exact`
    /// shift that shifts out set bits joins that guard.
    fn lower_scalar_shift_value(
        &self,
        opcode: InstructionOpcode,
        nsw: bool,
        nuw: bool,
        exact: bool,
        lhs: Expr,
        rhs: Expr,
        target: Type,
    ) -> Result<Expr> {
        let width = self.integer_width(&target)?;
        // CBMC cannot shift `c_bool` (`i1`); shift a 1-bit unsigned value instead.
        let int = self.int_type(&target, false)?;
        let lhs = lhs.cast_to(int.clone());
        // A constant count needs no guard: the shift is either always defined or always poison.
        // (A negative constant is a count of a signed type; leave it to the guard.)
        let constant = rhs
            .int_constant_value()
            .filter(|count| *count >= BigInt::from(0u8))
            .map(|count| count < BigInt::from(width));
        let rhs = rhs.cast_to(int.clone());
        let in_range = match constant {
            Some(false) => return Ok(self.poison(target)),
            Some(true) => None,
            None => Some(rhs.clone().lt(Expr::int_constant(width, int.clone()))),
        };
        let clamped_rhs = match &in_range {
            Some(in_range) => in_range.clone().ternary(rhs, int.zero()),
            None => rhs,
        };
        let shifted = match opcode {
            InstructionOpcode::Shl => {
                let shifted = lhs.clone().shl(clamped_rhs.clone());
                self.poison_on_wrap(opcode, nsw, nuw, lhs.clone(), clamped_rhs.clone(), shifted)?
            }
            InstructionOpcode::LShr => lhs.clone().lshr(clamped_rhs.clone()),
            InstructionOpcode::AShr => self
                .signed_view(lhs.clone())?
                .ashr(clamped_rhs.clone())
                .cast_to(int),
            _ => unreachable!("shift opcode dispatched incorrectly"),
        };
        // A set bit is shifted out iff shifting back does not recover `lhs`.
        let back = exact.then(|| shifted.clone().shl(clamped_rhs));
        let lost = back.clone().map(|back| back.neq(lhs.clone()));
        let message = if opcode == InstructionOpcode::LShr {
            "lshr exact shifting out a set bit"
        } else {
            "ashr exact shifting out a set bit"
        };
        let kept = self
            .poison_flag(lost, Some(message))
            .and(back)
            .map(|back| back.eq(lhs));
        let in_range = in_range.into_iter().chain(kept).reduce(Expr::and);
        let shifted = shifted.cast_to(target.clone());
        Ok(match in_range {
            Some(in_range) => in_range.ternary(shifted, self.poison(target)),
            None => shifted,
        })
    }

    fn lower_branch(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let predecessor = self.current_block.ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!(
                    "branch lowered without current block in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
        })?;
        match instruction.get_num_operands() {
            1 => {
                let dest = self.operand_block(
                    instruction,
                    0,
                    UnsupportedFeature::ControlFlow,
                    "malformed branch target",
                )?;
                body.push(self.branch_to(predecessor, dest)?);
                Ok(())
            }
            3 => {
                let cond = self.lower_operand(instruction, 0)?.cast_to(Type::bool());
                let true_dest = self.operand_block(
                    instruction,
                    1,
                    UnsupportedFeature::ControlFlow,
                    "malformed true branch target",
                )?;
                let false_dest = self.operand_block(
                    instruction,
                    2,
                    UnsupportedFeature::ControlFlow,
                    "malformed false branch target",
                )?;
                body.push(Stmt::if_then_else(
                    cond,
                    self.branch_to(predecessor, true_dest)?,
                    Some(self.branch_to(predecessor, false_dest)?),
                    loc,
                ));
                Ok(())
            }
            _ => Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!("unsupported branch shape in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into()),
        }
    }

    fn lower_switch(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let predecessor = self.current_block.ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!(
                    "switch lowered without current block in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let control = self.lower_operand(instruction, 0)?;
        let default_dest = self.operand_block(
            instruction,
            1,
            UnsupportedFeature::ControlFlow,
            "malformed switch default",
        )?;

        let mut cases = Vec::new();
        for successor_index in
            // SAFETY: `instruction` is a switch, a terminator as `LLVMGetNumSuccessors` requires.
            1..unsafe {
                inkwell::llvm_sys::core::LLVMGetNumSuccessors(instruction.as_value_ref())
            }
        {
            let case = self.lower_switch_case_value(instruction, successor_index)?;
            // SAFETY: `instruction` is a switch, and `successor_index` < its successor count.
            let dest = unsafe {
                BasicBlock::new(inkwell::llvm_sys::core::LLVMGetSuccessor(
                    instruction.as_value_ref(),
                    successor_index,
                ))
            }
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::ControlFlow,
                    format!("malformed switch destination in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
            })?;
            cases.push(SwitchCase::new(
                case.cast_to(control.typ().clone()),
                self.branch_to(predecessor, dest)?,
            ));
        }

        body.push(Stmt::switch(
            control,
            cases,
            Some(self.branch_to(predecessor, default_dest)?),
            loc,
        ));
        Ok(())
    }

    fn lower_switch_case_value(
        &mut self,
        instruction: InstructionValue<'ctx>,
        successor_index: u32,
    ) -> Result<Expr> {
        // Inkwell exposes switch successors as blocks only; case constants still come
        // from the raw C API indexed by successor, with slot 0 reserved for default.
        // SAFETY: `instruction` is a switch, and the caller passes 1 <= `successor_index` < its
        // successor count.
        let raw = unsafe { LLVMGetSwitchCaseValue(instruction.as_value_ref(), successor_index) };
        if raw.is_null() {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!("malformed switch case in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }
        // CBMC now requires switch case operands to carry a non-nil source location, but LLVM
        // case constants arrive as raw values detached from the parent switch instruction.
        // SAFETY: `raw` is a non-null case `ConstantInt`, so it has a basic (integer) type.
        self.lower_value(unsafe { BasicValueEnum::new(raw) })
            .map(|expr| expr.with_location(self.instruction_location(instruction)))
    }

    fn branch_to(
        &mut self,
        predecessor: BasicBlock<'ctx>,
        successor: BasicBlock<'ctx>,
    ) -> Result<Stmt> {
        self.branch_to_with_stmts(predecessor, successor, Vec::new())
    }

    fn branch_to_with_stmts(
        &mut self,
        predecessor: BasicBlock<'ctx>,
        successor: BasicBlock<'ctx>,
        mut stmts: Vec<Stmt>,
    ) -> Result<Stmt> {
        let loc = self.block_location(successor);
        stmts.extend(self.phi_edge_assignments(predecessor, successor)?);
        stmts.push(Stmt::goto(self.block_label(successor)?, loc));
        Ok(if stmts.len() == 1 {
            stmts.pop().unwrap()
        } else {
            Stmt::block(stmts, loc)
        })
    }

    fn lower_icmp(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let pred = instruction.get_icmp_predicate().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("malformed icmp in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        // SAFETY: `instruction` is an icmp, as `LLVMGetICmpSameSign` requires.
        let samesign = unsafe { LLVMGetICmpSameSign(instruction.as_value_ref()) != 0 };
        let lhs = self.lower_operand(instruction, 0)?;
        let rhs = self.lower_operand(instruction, 1)?;
        // CBMC symex narrows a pointer's value set (and propagates constants) only from a GOTO
        // guard that is the comparison itself, not a `c_bool` temporary holding it. So a compare
        // whose only use is the `br` right after it becomes that branch's condition directly.
        if analysis::sole_user_is_next(instruction)
            .is_some_and(|user| user.get_opcode() == InstructionOpcode::CondBr)
        {
            let value = self.lower_scalar_icmp_value(pred, samesign, lhs, rhs)?;
            self.values.insert(
                instruction.as_value_ref() as usize,
                value.with_location(loc),
            );
            return Ok(());
        }
        let result = self.declare_instruction_result(instruction)?;
        let value = if instruction.get_type().is_vector_type() {
            self.lower_vector_icmp_value(pred, samesign, lhs, rhs, result.typ().clone())?
        } else {
            self.lower_scalar_icmp_value(pred, samesign, lhs, rhs)?
        };
        body.push(Stmt::assign(
            result.clone(),
            value.cast_to(result.typ().clone()),
            loc,
        ));
        Ok(())
    }

    /// With `samesign`, the comparison is `poison` when exactly one operand is negative.
    fn lower_scalar_icmp_value(
        &self,
        pred: IntPredicate,
        samesign: bool,
        lhs: Expr,
        rhs: Expr,
    ) -> Result<Expr> {
        // Pointers have no sign to compare, so `samesign` on them fails closed here.
        let mixed_signs = if samesign {
            let signs = self
                .signed_view(lhs.clone())?
                .bitxor(self.signed_view(rhs.clone())?);
            let message = "icmp samesign of operands with different signs";
            self.poison_flag(Some(signs.is_negative()), Some(message))
        } else {
            None
        };
        let (lhs, rhs) = if lhs.typ().is_pointer() && rhs.typ().is_pointer() {
            match pred {
                // Keep equality in pointer sort so symex value-set tracking, null checks, and
                // function-pointer removal stay symbolic without forcing integer bit-blasting.
                // Differently recovered opaque-pointer pointees compare as `void *`.
                IntPredicate::EQ | IntPredicate::NE if lhs.typ() != rhs.typ() => (
                    lhs.cast_to(Type::void_pointer()),
                    rhs.cast_to(Type::void_pointer()),
                ),
                IntPredicate::EQ | IntPredicate::NE => (lhs, rhs),
                // CBMC pointer `<`/`<=`/`>`/`>=` asserts `__CPROVER_same_object` and compares only
                // `POINTER_OFFSET`, and `goto_check` instruments it with validity checks that
                // LLVM `icmp` does not imply. LLVM `icmp` compares pointer values as integers.
                // Offsets within `[0, OBJECT_SIZE]` of one object order like addresses, and symex
                // folds them for known pointees where `(size_t)a + 8 < (size_t)a + 137` stays
                // symbolic; anything else keeps the integer comparison. Integer addresses at or
                // above 2^(63 - object_bits) forge CBMC object tags and are not modeled faithfully.
                IntPredicate::UGT | IntPredicate::UGE | IntPredicate::ULT | IntPredicate::ULE => {
                    // A negative offset casts above any `OBJECT_SIZE`, so one unsigned bound
                    // suffices.
                    let in_bounds = |p: &Expr| {
                        // A built-in location keeps `goto_check` from asserting `p` valid.
                        let size = p
                            .clone()
                            .object_size()
                            .with_location(Location::builtin_function("icmp", None));
                        p.clone().pointer_offset().cast_to(Type::size_t()).le(size)
                    };
                    let guard = lhs
                        .clone()
                        .same_object(rhs.clone())
                        .and(in_bounds(&lhs))
                        .and(in_bounds(&rhs));
                    let as_off = self.lower_scalar_icmp_value(
                        pred,
                        false,
                        lhs.clone().pointer_offset(),
                        rhs.clone().pointer_offset(),
                    )?;
                    let as_int = self.lower_scalar_icmp_value(
                        pred,
                        false,
                        lhs.cast_to(Type::size_t()),
                        rhs.cast_to(Type::size_t()),
                    )?;
                    return Ok(guard.ternary(as_off, as_int));
                }
                _ => (lhs.cast_to(Type::size_t()), rhs.cast_to(Type::size_t())),
            }
        } else {
            (lhs, rhs)
        };
        let value = match pred {
            IntPredicate::EQ => lhs.eq(rhs),
            IntPredicate::NE => lhs.neq(rhs),
            IntPredicate::UGT => lhs.gt(rhs),
            IntPredicate::UGE => lhs.ge(rhs),
            IntPredicate::ULT => lhs.lt(rhs),
            IntPredicate::ULE => lhs.le(rhs),
            IntPredicate::SGT => self.signed_view(lhs)?.gt(self.signed_view(rhs)?),
            IntPredicate::SGE => self.signed_view(lhs)?.ge(self.signed_view(rhs)?),
            IntPredicate::SLT => self.signed_view(lhs)?.lt(self.signed_view(rhs)?),
            IntPredicate::SLE => self.signed_view(lhs)?.le(self.signed_view(rhs)?),
        };
        Ok(self.poison_if(mixed_signs, value))
    }

    fn lower_vector_icmp_value(
        &self,
        pred: IntPredicate,
        samesign: bool,
        lhs: Expr,
        rhs: Expr,
        result_type: Type,
    ) -> Result<Expr> {
        let lhs_len = lhs
            .typ()
            .len()
            .ok_or_else(|| self.vector_icmp_err("vector icmp expects vector operands"))?;
        let rhs_len = rhs
            .typ()
            .len()
            .ok_or_else(|| self.vector_icmp_err("vector icmp expects vector operands"))?;
        let result_lane_type = result_type
            .base_type()
            .cloned()
            .ok_or_else(|| self.vector_icmp_err("vector icmp expects a vector result"))?;
        let result_len = result_type
            .len()
            .ok_or_else(|| self.vector_icmp_err("vector icmp expects a vector result"))?;
        debug_assert_eq!(lhs_len, rhs_len);
        debug_assert_eq!(lhs_len, result_len);

        self.map_lanes(&result_type, |i| {
            let lhs_lane = self.aggregate_component(lhs.clone(), i)?;
            let rhs_lane = self.aggregate_component(rhs.clone(), i)?;
            Ok(self
                .lower_scalar_icmp_value(pred, samesign, lhs_lane, rhs_lane)?
                .cast_to(result_lane_type.clone()))
        })
    }

    fn vector_icmp_err(&self, msg: &str) -> Diagnostic {
        Diagnostic::unsupported_feature(
            UnsupportedFeature::Instruction,
            format!("{msg} in {}", self.function_name),
        )
        .with_symbol(self.function_name.clone())
    }

    fn lower_vector_minmax_value(
        &self,
        callee_name: &str,
        lhs: Expr,
        rhs: Expr,
        result_type: Type,
    ) -> Result<Expr> {
        let lhs_len = lhs.typ().len().ok_or_else(|| {
            self.unsupported_intrinsic(callee_name, "vector min/max expects vector operands")
        })?;
        let rhs_len = rhs.typ().len().ok_or_else(|| {
            self.unsupported_intrinsic(callee_name, "vector min/max expects vector operands")
        })?;
        let result_lane_type = result_type.base_type().cloned().ok_or_else(|| {
            self.unsupported_intrinsic(callee_name, "vector min/max expects a vector result")
        })?;
        if !result_lane_type.is_integer() {
            return Err(self
                .unsupported_intrinsic(callee_name, "vector min/max expects integer lanes")
                .into());
        }
        debug_assert_eq!(lhs_len, rhs_len);
        debug_assert_eq!(Some(lhs_len), result_type.len());

        let is_signed = callee_name.starts_with("llvm.s");
        let is_min = callee_name.starts_with("llvm.umin") || callee_name.starts_with("llvm.smin");
        self.map_lanes(&result_type, |i| {
            let lhs_lane = self.aggregate_component(lhs.clone(), i)?;
            let rhs_lane = self.aggregate_component(rhs.clone(), i)?;
            self.minmax_value(is_signed, is_min, lhs_lane, rhs_lane)
        })
    }

    /// Integer `min`/`max` of two scalars, as `llvm.{s,u}{min,max}` define it.
    fn minmax_value(&self, is_signed: bool, is_min: bool, lhs: Expr, rhs: Expr) -> Result<Expr> {
        let cmp = if is_signed {
            let lhs_cmp = self.signed_view(lhs.clone())?;
            let rhs_cmp = self.signed_view(rhs.clone())?;
            if is_min {
                lhs_cmp.lt(rhs_cmp)
            } else {
                lhs_cmp.gt(rhs_cmp)
            }
        } else if is_min {
            lhs.clone().lt(rhs.clone())
        } else {
            lhs.clone().gt(rhs.clone())
        };
        Ok(cmp.ternary(lhs, rhs))
    }

    fn lower_fcmp(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let pred = instruction.get_fcmp_predicate().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("malformed fcmp in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let lhs = self.lower_operand(instruction, 0)?;
        let rhs = self.lower_operand(instruction, 1)?;
        let result = self.declare_instruction_result(instruction)?;
        let typ = result.typ().clone();
        let value = match typ.base_type() {
            // `isnan` and the float comparisons are scalar-only in GOTO.
            Some(lane) if typ.is_vector() => self.map_lanes(&typ, |i| {
                let lhs = self.aggregate_component(lhs.clone(), i)?;
                let rhs = self.aggregate_component(rhs.clone(), i)?;
                Ok(Self::fcmp_value(pred, lhs, rhs).cast_to(lane.clone()))
            })?,
            _ => Self::fcmp_value(pred, lhs, rhs).cast_to(typ),
        };
        body.push(Stmt::assign(result, value, loc));
        Ok(())
    }

    /// Scalar LLVM `fcmp`.
    fn fcmp_value(pred: FloatPredicate, lhs: Expr, rhs: Expr) -> Expr {
        let unordered = lhs.clone().is_nan().or(rhs.clone().is_nan());
        // LLVM `fcmp` predicates are defined in terms of IEEE ordered/unordered behavior, so NaN
        // handling must stay explicit instead of relying on plain relational operators alone.
        match pred {
            FloatPredicate::PredicateFalse => Expr::bool_false(),
            FloatPredicate::PredicateTrue => Expr::bool_true(),
            FloatPredicate::ORD => unordered.clone().not(),
            FloatPredicate::UNO => unordered.clone(),
            FloatPredicate::OEQ => unordered.clone().not().and(lhs.clone().feq(rhs.clone())),
            FloatPredicate::OGE => unordered.clone().not().and(lhs.clone().ge(rhs.clone())),
            FloatPredicate::OGT => unordered.clone().not().and(lhs.clone().gt(rhs.clone())),
            FloatPredicate::OLE => unordered.clone().not().and(lhs.clone().le(rhs.clone())),
            FloatPredicate::OLT => unordered.clone().not().and(lhs.clone().lt(rhs.clone())),
            FloatPredicate::ONE => unordered.clone().not().and(lhs.clone().fneq(rhs.clone())),
            FloatPredicate::UEQ => unordered.clone().or(lhs.clone().feq(rhs.clone())),
            FloatPredicate::UGE => unordered.clone().or(lhs.clone().ge(rhs.clone())),
            FloatPredicate::UGT => unordered.clone().or(lhs.clone().gt(rhs.clone())),
            FloatPredicate::ULE => unordered.clone().or(lhs.clone().le(rhs.clone())),
            FloatPredicate::ULT => unordered.clone().or(lhs.clone().lt(rhs.clone())),
            FloatPredicate::UNE => unordered.or(lhs.fneq(rhs)),
        }
    }

    fn lower_fneg(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let operand = self.lower_operand(instruction, 0)?;
        let result = self.declare_instruction_result(instruction)?;
        body.push(Stmt::assign(
            result.clone(),
            operand.cast_to(result.typ().clone()).neg(),
            loc,
        ));
        Ok(())
    }

    fn lower_alloca(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let count_value = self.operand_value(
            instruction,
            0,
            UnsupportedFeature::Instruction,
            "malformed alloca element count",
        )?;
        let allocated_llvm = instruction.get_allocated_type().map_err(|_| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("malformed alloca in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let usage = match count_value {
            BasicValueEnum::IntValue(count) if count.get_zero_extended_constant() == Some(1) => {
                MemoryUse::Object
            }
            _ => MemoryUse::Stride,
        };
        let mut allocated = self.types.lower_memory(allocated_llvm, usage)?;
        self.insert_pending_aggregate_symbols();
        let result_type = self.types.lower_instruction_result(instruction)?;
        let ptr = match count_value {
            BasicValueEnum::IntValue(count) => {
                if let Some(count) = count.get_zero_extended_constant() {
                    if count != 1 {
                        allocated = allocated.array_of(count as usize);
                    }
                    let slot = self.declare_hidden_local("alloca", allocated, loc);
                    self.alloca_slots
                        .insert(instruction.as_value_ref() as usize, slot.clone());
                    if count != 1 {
                        slot.array_to_ptr()
                    } else {
                        slot.address_of()
                    }
                } else {
                    let count_expr = self.lower_operand(instruction, 0)?.cast_to(Type::size_t());
                    self.check_alloca_scope(instruction)?;
                    // Exact VLA types refer to a named bound symbol, so materialize the runtime
                    // count in a hidden local before constructing the array type.
                    let (size_local, size_name) =
                        self.hidden_local_symbol("alloca_size", Type::size_t(), loc);
                    // Zero, not nondet, on paths that jump past the allocation to the VLA's DECL.
                    let zero = Some(Type::size_t().zero());
                    self.prologue
                        .push(Stmt::decl(size_local.clone(), zero, loc));
                    body.push(Stmt::assign(size_local.clone(), count_expr, loc));
                    let vla_type = allocated.variable_array_of(size_name);
                    let (slot, _) = self.hidden_local_symbol("alloca", vla_type, loc);
                    body.push(Stmt::decl(slot.clone(), None, loc));
                    self.alloca_slots
                        .insert(instruction.as_value_ref() as usize, slot.clone());
                    slot.array_to_ptr()
                }
            }
            _ => {
                return Err(Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!("expected integer operand in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
                .into());
            }
        };
        // Model `%p = alloca T` as a hidden local plus the SSA value for the resulting pointer.
        // `alloca T, 1` returns `&slot`, while counted allocas return a pointer to the first
        // element of the synthesized array object (`&slot[0]`) rather than a pointer to the
        // array itself cast to `T *`. That matches LLVM's result type and gives CBMC the same
        // object/bounds shape it uses for exact VLAs.
        self.values.insert(
            instruction.as_value_ref() as usize,
            ptr.cast_to(result_type).with_location(loc),
        );
        Ok(())
    }

    /// A dynamic `alloca` is one VLA object, declared once in the function's scope; goto-convert
    /// kills it on a backward jump past it, while LLVM gives each execution fresh memory until
    /// `stackrestore` or return. That matches only if every cycle through the `alloca` passes a
    /// `stackrestore` of a `stacksave` before it in its block, so fail closed otherwise.
    fn check_alloca_scope(&self, alloca: InstructionValue<'ctx>) -> Result<()> {
        let block = alloca.get_parent().expect("instruction in a block");
        if !analysis::reaches(block, block) {
            return Ok(());
        }
        let scoped = std::iter::successors(alloca.get_previous_instruction(), |i| {
            i.get_previous_instruction()
        })
        .filter(|&i| analysis::is_intrinsic_call(i, "llvm.stacksave"))
        .any(|save| {
            let restores: Vec<_> = self.stack_restores(save).collect();
            let cut: HashSet<_> = (restores.iter())
                .map(|restore| restore.get_parent().expect("instruction in a block"))
                .map(|restore| restore.as_mut_ptr())
                .collect();
            // A restore before the `alloca` in its block frees only what a later save covers.
            restores
                .iter()
                .any(|&restore| analysis::follows_in_block(alloca, restore))
                || !analysis::reaches_avoiding(block, block, |bb| cut.contains(&bb))
        });
        if scoped {
            return Ok(());
        }
        Err(Diagnostic::unsupported_feature(
            UnsupportedFeature::Instruction,
            "unsupported dynamic alloca in a loop without a stacksave and stackrestore that free it \
             on every iteration",
        )
        .with_symbol(self.function_name.clone())
        .with_location(self.instruction_location(alloca))
        .into())
    }

    /// The `stackrestore` calls of `save`.
    fn stack_restores(
        &self,
        save: InstructionValue<'ctx>,
    ) -> impl Iterator<Item = InstructionValue<'ctx>> {
        self.function
            .get_basic_blocks()
            .into_iter()
            .flat_map(|block| block.get_instructions())
            .filter(move |&i| {
                analysis::is_intrinsic_call(i, "llvm.stackrestore")
                    && i.get_operand(0)
                        .and_then(|op| op.value())
                        .and_then(analysis::stack_save)
                        == Some(save)
            })
    }

    fn lower_load(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let result = self.declare_instruction_result(instruction)?;
        self.types
            .check_memory_layout(instruction.get_type(), MemoryUse::Access)?;
        let ptr = self.lower_operand(instruction, 0)?;
        if let Some(slot) = self.direct_load_pointee(&ptr, result.typ()) {
            body.push(Stmt::assign(
                result.clone(),
                slot.cast_to(result.typ().clone()),
                loc,
            ));
            return Ok(());
        }
        body.push(Stmt::assign(
            result.clone(),
            ptr.cast_to(result.typ().clone().to_pointer()).dereference(),
            loc,
        ));
        Ok(())
    }

    fn lower_store(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let stored = self.operand_value(
            instruction,
            0,
            UnsupportedFeature::Instruction,
            "malformed store value",
        )?;
        let value = self.lower_value(stored)?;
        let ptr = self.lower_operand(instruction, 1)?;
        let stored_type = self
            .types
            .lower_memory(stored.get_type(), MemoryUse::Access)?;
        self.insert_pending_aggregate_symbols();
        if let Some(slot) = self.direct_store_slot(&ptr, &stored_type) {
            body.push(Stmt::assign(slot, value.cast_to(stored_type), loc));
            return Ok(());
        }
        body.push(Stmt::assign(
            ptr.cast_to(stored_type.clone().to_pointer()).dereference(),
            value.cast_to(stored_type),
            loc,
        ));
        Ok(())
    }

    fn lower_gep(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        // Vector GEPs compute one address per lane; only the scalar form is lowered.
        if instruction.get_type().is_vector_type() {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("unsupported vector getelementptr in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into());
        }
        let base = self.lower_operand(instruction, 0)?;
        let source = instruction.get_gep_source_element_type().map_err(|_| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("malformed getelementptr in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let source_type = self.types.lower_memory(source, MemoryUse::Stride)?;
        self.insert_pending_aggregate_symbols();

        let ptr = self.compute_gep_address(instruction, base, source_type)?;
        let result_type = self.types.lower_instruction_result(instruction)?;
        if self.is_direct_address_expr(&ptr) {
            // Preserve direct address expressions as SSA values so later loads and stores can
            // keep array/member structure instead of falling back to generic pointer arithmetic.
            self.values.insert(
                instruction.as_value_ref() as usize,
                ptr.cast_to(result_type).with_location(loc),
            );
            return Ok(());
        }
        let result = self.declare_instruction_result(instruction)?;
        body.push(Stmt::assign(
            result.clone(),
            ptr.cast_to(result.typ().clone()),
            loc,
        ));
        Ok(())
    }

    fn lower_cast(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let value = self.lower_operand(instruction, 0)?;
        let result = self.declare_instruction_result(instruction)?;
        let opcode = instruction.get_opcode();
        let target = result.typ().clone();
        let raw = instruction.as_value_ref();
        let (nneg, nuw, nsw) = match opcode {
            // SAFETY: zext/uitofp are `PossiblyNonNegInst`s, as `LLVMGetNNeg` requires.
            InstructionOpcode::ZExt | InstructionOpcode::UIToFP => unsafe {
                (LLVMGetNNeg(raw) != 0, false, false)
            },
            // SAFETY: `LLVMGetN{U,S}W` call `Instruction::hasNo*Wrap`, which accept trunc.
            InstructionOpcode::Trunc => unsafe {
                (false, LLVMGetNUW(raw) != 0, LLVMGetNSW(raw) != 0)
            },
            _ => (false, false, false),
        };
        // `nneg` on a negative source, and `trunc nuw`/`nsw` that change the zero/sign-extended
        // value, make the result `poison`.
        let scalar_cast = |value: Expr, target: &Type| -> Result<Expr> {
            let cast = self.scalar_cast(opcode, value.clone(), target)?;
            let back = |extend| self.scalar_cast(extend, cast.clone(), value.typ());
            let mut changed = Vec::new();
            if nneg {
                let negative = self.signed_view(value.clone())?.is_negative();
                let message = if opcode == InstructionOpcode::ZExt {
                    "zext nneg of a negative value"
                } else {
                    "uitofp nneg of a negative value"
                };
                changed.extend(self.poison_flag(Some(negative), Some(message)));
            }
            if nuw {
                let lost = back(InstructionOpcode::ZExt)?.neq(value.clone());
                let message = Some("trunc nuw changing the value");
                changed.extend(self.poison_flag(Some(lost), message));
            }
            if nsw {
                let lost = back(InstructionOpcode::SExt)?.neq(value.clone());
                let message = Some("trunc nsw changing the value");
                changed.extend(self.poison_flag(Some(lost), message));
            }
            Ok(self.poison_if(changed.into_iter().reduce(Expr::or), cast))
        };
        let cast = match (opcode, target.base_type()) {
            (InstructionOpcode::BitCast, _) => {
                self.lower_bitcast_value(instruction, value, target)?
            }
            // Vector casts convert lane by lane; GOTO cannot cast between vector element types.
            (_, Some(lane)) if instruction.get_type().is_vector_type() => self
                .map_lanes(&target, |i| {
                    scalar_cast(self.aggregate_component(value.clone(), i)?, lane)
                })?,
            _ => scalar_cast(value, &target)?,
        };
        body.push(Stmt::assign(result, cast, loc));
        Ok(())
    }

    /// Lower a non-bitcast LLVM conversion of a single (non-vector) value to `target`.
    fn scalar_cast(&self, opcode: InstructionOpcode, value: Expr, target: &Type) -> Result<Expr> {
        Ok(match opcode {
            // LLVM signed extension is not a plain type-width change in our normalized
            // unsigned-bitvector world, so reinterpret the source as signed first.
            InstructionOpcode::SExt => self
                .signed_view(value)?
                .cast_to(target.to_signed().unwrap_or_else(|| target.clone()))
                .cast_to(target.clone()),
            // `i1` lowers to 8-bit `c_bool`, so truncate through a 1-bit bitvector first to
            // extract the least-significant bit instead of the low byte.
            InstructionOpcode::Trunc if target.is_c_bool() => value
                .cast_to(Type::unsigned_int(1_u32))
                .cast_to(target.clone()),
            // Integers are unsigned bitvectors (and `i1` is `c_bool`, which CBMC cannot convert a
            // float to), so convert through the signedness- and width-correct integer type.
            InstructionOpcode::SIToFP => self.signed_view(value)?.cast_to(target.clone()),
            InstructionOpcode::FPToSI | InstructionOpcode::FPToUI => {
                self.fp_to_int(opcode == InstructionOpcode::FPToSI, value, target, false)?
            }
            InstructionOpcode::ZExt
            | InstructionOpcode::Trunc
            | InstructionOpcode::PtrToInt
            | InstructionOpcode::PtrToAddr
            | InstructionOpcode::IntToPtr
            | InstructionOpcode::AddrSpaceCast
            | InstructionOpcode::FPExt
            | InstructionOpcode::FPTrunc
            | InstructionOpcode::UIToFP => value.cast_to(target.clone()),
            _ => unreachable!("cast opcode dispatched incorrectly"),
        })
    }

    /// Lower `fptosi` (`signed`) or `fptoui` of a scalar float to `target`, or with `saturate`
    /// their `llvm.fpto[su]i.sat` intrinsics.
    ///
    /// The result is `poison` unless the value truncated toward zero fits `target`, i.e. unless
    /// `lo - 1 < value < hi`. Out-of-range values (and NaN) become nondet, as literal `poison`
    /// does. `lo` and `hi` are powers of two, so exact in any float type; `lo - 1` is exact iff it
    /// fits the significand, and otherwise no float lies strictly between it and `lo`.
    fn fp_to_int(&self, signed: bool, value: Expr, target: &Type, saturate: bool) -> Result<Expr> {
        let int = self.int_type(target, signed)?;
        let width = self.integer_width(&int)?;
        let precision = match value.typ() {
            Type::Float16 => 11,
            Type::Float => 24,
            Type::Double => 53,
            Type::Float128 => 113,
            typ => {
                return Err(Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!(
                        "unsupported float-to-int source {typ:?} in {}",
                        self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
                .into());
            }
        };
        let (lo, hi) = if signed {
            let half = BigInt::from(1u8) << (width - 1);
            (-half.clone(), half)
        } else {
            (BigInt::from(0u8), BigInt::from(1u8) << width)
        };
        let float = |v: BigInt| {
            Expr::int_constant(v, Type::signed_int(width + 2)).cast_to(value.typ().clone())
        };
        let below_lo = &lo - 1u8;
        let above_lo = if below_lo.magnitude().bits() <= precision {
            value.clone().gt(float(below_lo))
        } else {
            value.clone().ge(float(lo))
        };
        let in_range = above_lo.and(value.clone().lt(float(hi)));
        // `llvm.fpto[su]i.sat` clamps to the nearest bound instead, and maps NaN to 0.
        let out_of_range = if saturate {
            let (min, max) = if signed {
                (
                    self.integer_signed_min_value(&int)?,
                    self.integer_signed_max_value(&int)?,
                )
            } else {
                (int.zero(), self.integer_max_value(&int)?)
            };
            let zero = float(BigInt::from(0u8));
            let clamped = value
                .clone()
                .gt(zero.clone())
                .ternary(max, value.clone().lt(zero).ternary(min, int.zero()));
            clamped.cast_to(target.clone())
        } else {
            self.poison(target.clone())
        };
        Ok(in_range.ternary(value.cast_to(int).cast_to(target.clone()), out_of_range))
    }

    fn lower_bitcast_value(
        &self,
        instruction: InstructionValue<'ctx>,
        value: Expr,
        result_type: Type,
    ) -> Result<Expr> {
        if *value.typ() == result_type {
            return Ok(value);
        }
        let source_type = self
            .operand_value(
                instruction,
                0,
                UnsupportedFeature::Instruction,
                "malformed bitcast source",
            )?
            .get_type()
            .as_any_type_enum();
        let target_type = instruction.get_type();
        let (src_vector, dst_vector) = (source_type.is_vector_type(), target_type.is_vector_type());
        if !src_vector && !dst_vector {
            if value.typ().is_floating_point() || result_type.is_floating_point() {
                return Ok(value.transmute_to(result_type, self.symbols));
            }
            return Ok(value.cast_to(result_type));
        }
        if self.symbols.machine_model().is_big_endian {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "big-endian vector bitcast is unsupported in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }
        // A vector bitcast repacks bits through an integer of the total width, which LLVM's
        // verifier guarantees is the same for source and result. Widths come from the LLVM types,
        // not the lowered GOTO types: LLVM `i1` lowers to 8-bit `c_bool`, which would hide the
        // single-bit lanes of `<N x i1>` masks. Non-integer lanes or scalars are rejected by the
        // width queries (fail closed).
        let packed = if src_vector {
            let (lane_count, lane_bits) = self.llvm_fixed_vector_layout(source_type)?;
            self.pack_vector_lanes(value, lane_count, lane_bits)?
        } else {
            value.cast_to(Type::unsigned_int(self.llvm_scalar_bit_width(source_type)?))
        };
        if !dst_vector {
            return Ok(packed.cast_to(result_type));
        }
        let (_, lane_bits) = self.llvm_fixed_vector_layout(target_type)?;
        let Some(lane) = result_type.base_type() else {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "vector bitcast to a non-vector type in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .into());
        };
        // Little endian: lane `i` holds bits `[i * lane_bits, (i + 1) * lane_bits)`.
        self.map_lanes(&result_type, |i| {
            let shift = Expr::int_constant(i as u64 * lane_bits, packed.typ().clone());
            self.scalar_cast(InstructionOpcode::Trunc, packed.clone().lshr(shift), lane)
        })
    }

    /// Pack `lane_count` lanes of `lane_bits` (LLVM widths) into one unsigned integer, lane 0 in
    /// the least-significant bits, as a little-endian bitcast lays them out.
    fn pack_vector_lanes(&self, value: Expr, lane_count: u64, lane_bits: u64) -> Result<Expr> {
        let packed_type = Type::unsigned_int(lane_count * lane_bits);
        let mut packed = Expr::int_constant(0, packed_type.clone());
        for lane in 0..lane_count {
            let shift = Expr::int_constant(lane * lane_bits, packed_type.clone());
            let lane_expr = self
                .aggregate_component(value.clone(), lane as usize)?
                .cast_to(packed_type.clone());
            packed = packed.bitor(lane_expr.shl(shift));
        }
        Ok(packed)
    }

    fn llvm_fixed_vector_layout(&self, typ: AnyTypeEnum<'ctx>) -> Result<(u64, u64)> {
        let AnyTypeEnum::VectorType(vector) = typ else {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("expected fixed vector type in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .into());
        };
        Ok((
            vector.get_size().into(),
            self.llvm_scalar_bit_width(vector.get_element_type().as_any_type_enum())?,
        ))
    }

    fn llvm_scalar_bit_width(&self, typ: AnyTypeEnum<'ctx>) -> Result<u64> {
        match typ {
            AnyTypeEnum::IntType(int) => Ok(int.get_bit_width().into()),
            _ => Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "unsupported LLVM bitcast width query in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .into()),
        }
    }

    fn lower_select(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let cond = self.lower_operand(instruction, 0)?;
        let result = self.declare_instruction_result(instruction)?;
        let then_value = self
            .lower_operand(instruction, 1)?
            .cast_to(result.typ().clone());
        let else_value = self
            .lower_operand(instruction, 2)?
            .cast_to(result.typ().clone());
        let value = if instruction
            .get_operand(0)
            .and_then(|op| op.value())
            .is_some_and(|op| op.get_type().is_vector_type())
        {
            // A vector condition selects each lane independently.
            self.map_lanes(result.typ(), |i| {
                Ok(self
                    .aggregate_component(cond.clone(), i)?
                    .cast_to(Type::bool())
                    .ternary(
                        self.aggregate_component(then_value.clone(), i)?,
                        self.aggregate_component(else_value.clone(), i)?,
                    ))
            })?
        } else {
            cond.cast_to(Type::bool()).ternary(then_value, else_value)
        };
        body.push(Stmt::assign(result, value, loc));
        Ok(())
    }

    fn lower_freeze(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let value = self.lower_operand(instruction, 0)?;
        // `freeze` only differs from identity on poison/undef inputs. The current translator does
        // not model LLVM poison explicitly, so preserve all defined executions by reusing the
        // operand as-is.
        self.assign_result(instruction, body, value)
    }

    fn lower_return(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        // Opaque-pointer values can pick up more specific pointee hints than the function
        // signature at individual return sites. Cast them back to the declared return
        // type so all exits use one CBMC pointer sort.
        let return_type = self.lowered_return_type();
        let value = (instruction.get_num_operands() != 0)
            .then(|| self.lower_operand(instruction, 0))
            .transpose()?
            .map(|value| value.cast_to(return_type));
        body.push(Stmt::ret(value, loc));
        Ok(())
    }

    fn lower_call(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let call = CallSiteValue::try_from(instruction).map_err(|_| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("malformed call instruction in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
        })?;

        // SAFETY: `call` is a call site (`CallBase`), as `LLVMGetCalledValue` requires.
        let raw_callee = unsafe { LLVMGetCalledValue(call.as_value_ref()) };
        if self.try_lower_inline_asm_call(instruction, raw_callee, body)? {
            return Ok(());
        }
        if let Some(callee) = super::direct_callee(instruction) {
            let callee_name = callee.get_name().to_string_lossy().into_owned();
            if super::is_metadata_noop_intrinsic(&callee_name) {
                // LLVM debug and alias-scope intrinsics carry metadata-only bookkeeping. Drop
                // them before lowering operands so metadata or `poison` arguments never enter
                // the semantic translation path.
                return Ok(());
            }
            if callee_name == "llvm.allow.runtime.check" {
                // Takes a `metadata` operand that cannot be lowered; the compiler may choose
                // either answer at each call, so cover both.
                let typ = self.types.lower_instruction_result(instruction)?;
                let value = util::nondet_expr(typ, self.symbols);
                return self.assign_result(instruction, body, value);
            }
            let args = (0..call.count_arguments())
                .map(|index| self.lower_operand(instruction, index))
                .collect::<Result<Vec<_>>>()?;
            let replacement = self.replacement_symbol(&callee_name);
            if replacement.is_none()
                && self.try_lower_special_call(instruction, &callee_name, &args, body)?
            {
                self.report.resolved_function(&callee_name);
                if super::is_reserved(&callee_name) {
                    // Intrinsics and CBMC builtins never raise.
                    return Ok(());
                }
                return self.propagate_exception(instruction, call, body, loc);
            }

            let contract = (!self.suppress_contracts)
                .then(|| self.contracts.function(callee_name.as_str()))
                .flatten()
                .cloned();
            if contract.is_some() {
                self.report
                    .relied_contract(&callee_name, replacement.is_some());
            }
            if let Some(contract) = &contract
                && replacement.is_none()
            {
                self.lower_requires_helper(contract, &callee_name, &args, body, loc)?;
            }
            let snapshot = if let Some(contract) = &contract
                && replacement.is_none()
            {
                self.lower_snapshot_helper(contract, &callee_name, &args, body, loc)?
            } else {
                None
            };

            let effective_callee = replacement.unwrap_or_else(|| {
                contract
                    .as_ref()
                    .and_then(|contract| contract.model.as_deref())
                    .unwrap_or(callee_name.as_str())
            });
            let function_expr = self.function_expr(effective_callee, loc)?;
            self.emit_call_result(instruction, function_expr, args.clone(), body, loc)?;
            self.propagate_exception(instruction, call, body, loc)?;
            if let Some(contract) = &contract
                && replacement.is_none()
            {
                self.lower_ensures_helper(
                    contract,
                    &callee_name,
                    &args,
                    snapshot,
                    instruction,
                    body,
                    loc,
                )?;
            }
            return Ok(());
        }

        let args = (0..call.count_arguments())
            .map(|index| self.lower_operand(instruction, index))
            .collect::<Result<Vec<_>>>()?;
        self.lower_indirect_call(instruction, raw_callee, args, body, loc)?;
        self.propagate_exception(instruction, call, body, loc)
    }

    fn lower_indirect_call(
        &mut self,
        instruction: InstructionValue<'ctx>,
        raw_callee: LLVMValueRef,
        args: Vec<Expr>,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        if let Some(dispatch) = self.fp_dispatch {
            return self.lower_indirect_dispatch(
                instruction,
                raw_callee,
                args,
                dispatch,
                body,
                loc,
            );
        }
        let function_expr = self.indirect_callee_expr(instruction, raw_callee, loc)?;
        self.emit_call_result(instruction, function_expr, args, body, loc)
    }

    /// `--fp-groups`: an indirect `call` or `invoke` as
    /// `if (fp == &f1) f1(..) else if .. else assert(false)` over [`FpDispatch::candidates`], so
    /// CBMC never offers out-of-group targets.
    fn lower_indirect_dispatch(
        &mut self,
        instruction: InstructionValue<'ctx>,
        raw_callee: LLVMValueRef,
        args: Vec<Expr>,
        dispatch: &FpDispatch,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        if !instruction.get_type().is_void_type() {
            // Declare the result even if no candidate exists, so later uses still resolve.
            self.declare_instruction_result(instruction)?;
        }
        // SAFETY: `raw_callee` is a call's callee operand, a live pointer (basic-typed) value.
        let target = self
            .lower_value(unsafe { BasicValueEnum::new(raw_callee) })?
            .cast_to(Type::void_pointer());
        // SAFETY: `instruction` is a `CallBase`, as `LLVMGetCalledFunctionType` requires.
        let typ = unsafe { LLVMGetCalledFunctionType(instruction.as_value_ref()) } as usize;
        let candidates = dispatch.candidates(&self.function_name, typ);
        let message = format!(
            "indirect call target is one of the --fp-groups candidates [{}]",
            candidates.join(", ")
        );
        let mut otherwise = vec![
            Stmt::assert_false("function_pointer", &message, loc),
            Stmt::assume(Expr::bool_false(), loc),
        ];
        for name in candidates.iter().rev() {
            let effective = self.indirect_candidate_callee(name, loc)?;
            let function_expr = self.function_expr(&effective, loc)?;
            let mut then = vec![];
            self.emit_call_result(instruction, function_expr, args.clone(), &mut then, loc)?;
            let address = self
                .function_expr(name, loc)?
                .address_of()
                .cast_to(Type::void_pointer());
            otherwise = vec![Stmt::if_then_else(
                target.clone().eq(address),
                Stmt::block(then, loc),
                Some(Stmt::block(otherwise, loc)),
                loc,
            )];
        }
        body.extend(otherwise);
        Ok(())
    }

    /// The function a dispatched call to `name` runs: its replacement or plain `model`, as for
    /// direct calls. Other call-site contracts (`requires`/`ensures`) are not supported here.
    fn indirect_candidate_callee(&mut self, name: &str, loc: Location) -> Result<String> {
        if let Some(replacement) = self.replacement_symbol(name) {
            self.report.relied_contract(name, true);
            return Ok(replacement.to_owned());
        }
        let Some(contract) = self
            .contracts
            .function(name)
            .filter(|_| !self.suppress_contracts)
        else {
            return Ok(name.to_owned());
        };
        if contract.requires.is_some() || contract.ensures.is_some() || contract.snapshot.is_some()
        {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("--fp-groups: indirect-call candidate `{name}` has a call-site contract"),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into());
        }
        self.report.relied_contract(name, false);
        Ok(contract.model.as_deref().unwrap_or(name).to_owned())
    }

    fn lower_invoke(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let predecessor = self.current_block.ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!(
                    "invoke lowered without current block in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
        })?;
        // SAFETY: `instruction` is an invoke, as `LLVMGetNormalDest` requires.
        let normal_dest = unsafe { BasicBlock::new(LLVMGetNormalDest(instruction.as_value_ref())) }
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::ControlFlow,
                    format!("malformed invoke normal edge in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
                .with_location(loc)
            })?;
        // SAFETY: `instruction` is an invoke, as `LLVMGetUnwindDest` requires.
        let unwind_dest = unsafe { BasicBlock::new(LLVMGetUnwindDest(instruction.as_value_ref())) }
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::ControlFlow,
                    format!("malformed invoke unwind edge in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
                .with_location(loc)
            })?;
        let args = self.invoke_args(instruction)?;
        // SAFETY: `instruction` is an invoke (`CallBase`), as `LLVMGetCalledValue` requires.
        let raw_callee = unsafe { LLVMGetCalledValue(instruction.as_value_ref()) };
        if self.try_lower_inline_asm_call(instruction, raw_callee, body)? {
            body.push(self.branch_to(predecessor, normal_dest)?);
            return Ok(());
        }

        if let Some(callee) = super::direct_callee(instruction) {
            let callee_name = callee.get_name().to_string_lossy().into_owned();
            let replacement = self.replacement_symbol(&callee_name);
            if replacement.is_none()
                && self.try_lower_special_call(instruction, &callee_name, &args, body)?
            {
                self.report.resolved_function(&callee_name);
                body.push(self.branch_on_exception(predecessor, normal_dest, unwind_dest)?);
                return Ok(());
            }

            let contract = (!self.suppress_contracts)
                .then(|| self.contracts.function(callee_name.as_str()))
                .flatten()
                .cloned();
            if contract.is_some() {
                self.report.relied_contract(&callee_name, false);
            }
            // `validate_contract_replacement_uses` rejects these before lowering; stay
            // fail-closed here rather than silently ignoring the requested replacement.
            if replacement.is_some() {
                return Err(Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    super::invoke_replacement_message(&callee_name),
                )
                .with_symbol(callee_name)
                .with_location(loc)
                .into());
            }
            if let Some(contract) = &contract {
                self.lower_requires_helper(contract, &callee_name, &args, body, loc)?;
            }
            let snapshot = if let Some(contract) = &contract {
                self.lower_snapshot_helper(contract, &callee_name, &args, body, loc)?
            } else {
                None
            };

            let effective_callee = contract
                .as_ref()
                .and_then(|contract| contract.model.as_deref())
                .unwrap_or(callee_name.as_str());
            let function_expr = self.function_expr(effective_callee, loc)?;
            self.emit_call_result(instruction, function_expr, args.clone(), body, loc)?;

            let mut normal_stmts = Vec::new();
            if let Some(contract) = &contract {
                self.lower_ensures_helper(
                    contract,
                    &callee_name,
                    &args,
                    snapshot,
                    instruction,
                    &mut normal_stmts,
                    loc,
                )?;
            }
            body.push(self.branch_on_exception_with_normal_stmts(
                predecessor,
                normal_dest,
                unwind_dest,
                normal_stmts,
            )?);
            return Ok(());
        }

        self.lower_indirect_call(instruction, raw_callee, args, body, loc)?;
        body.push(self.branch_on_exception(predecessor, normal_dest, unwind_dest)?);
        Ok(())
    }

    fn lower_callbr(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let predecessor = self.current_block.ok_or_else(|| {
            self.unsupported_control_flow("callbr lowered without current block", loc)
        })?;
        let raw_instruction = instruction.as_value_ref();
        // SAFETY: `raw_instruction` is a callbr (`CallBase`), as `LLVMGetCalledValue` requires.
        let raw_callee = unsafe { LLVMGetCalledValue(raw_instruction) };
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if unsafe { LLVMIsAInlineAsm(raw_callee) }.is_null() {
            return Err(self
                .unsupported_control_flow("unsupported non-assembly callbr", loc)
                .into());
        }

        // A callbr's successors are its fallthrough followed by its indirect destinations, so
        // the generic terminator API enumerates exactly the edges this lowering must cover.
        // SAFETY: callbr is a terminator, as `LLVMGetNumSuccessors` requires.
        let successor_count = unsafe { LLVMGetNumSuccessors(raw_instruction) };
        if successor_count < 2 {
            return Err(self
                .unsupported_control_flow(
                    "callbr without an indirect destination is unsupported",
                    loc,
                )
                .into());
        }
        // SAFETY: `LLVMGetNumOperandBundles` casts to `CallBase`, which callbr is.
        if unsafe { LLVMGetNumOperandBundles(raw_instruction) } != 0 {
            return Err(self
                .unsupported_control_flow("callbr operand bundles are unsupported", loc)
                .into());
        }
        // Arguments, one label per successor, and the callee plus fallthrough operands. Anything
        // else means an operand shape this lowering does not understand.
        // SAFETY: callbr is a `CallBase`, as `LLVMGetNumArgOperands` requires.
        let expected_operands = unsafe { LLVMGetNumArgOperands(raw_instruction) }
            .checked_add(successor_count)
            .and_then(|count| count.checked_add(1))
            .ok_or_else(|| self.unsupported_control_flow("callbr operand count overflow", loc))?;
        if instruction.get_num_operands() != expected_operands {
            return Err(self
                .unsupported_control_flow("unexpected callbr operand count", loc)
                .into());
        }

        let successors = (0..successor_count)
            .map(|index| {
                // SAFETY: `raw_instruction` is a callbr, and `index` < its successor count.
                unsafe { BasicBlock::new(LLVMGetSuccessor(raw_instruction, index)) }
                    .ok_or_else(|| self.unsupported_control_flow("malformed callbr successor", loc))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;

        // Unlike an ordinary call, even empty asm in a callbr may select an indirect edge.
        // Require an exact compiled model for its state effects before conservatively allowing
        // every destination declared by the LLVM instruction.
        let metadata = super::asm_manifest::decode_inline_asm(raw_callee)?;
        if !self.try_lower_inline_asm_model(instruction, &metadata, body, loc)? {
            return Err(self.unsupported_inline_asm(instruction, loc));
        }
        let branches = successors
            .into_iter()
            .map(|successor| self.branch_to(predecessor, successor))
            .collect::<Result<Vec<_>>>()?;
        body.push(self.nondeterministic_branches(branches, loc)?);
        Ok(())
    }

    fn lower_landingpad(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        self.validate_landingpad_shape(instruction)?;
        let result = self.declare_instruction_result(instruction)?;
        let fields = result
            .typ()
            .lookup_components(self.symbols)
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::ControlFlow,
                    format!(
                        "landingpad result is not a lowered aggregate in {}",
                        self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
                .with_location(loc)
            })?;
        if fields.len() < 2 {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::ControlFlow,
                format!(
                    "landingpad result shape is unsupported in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into());
        }
        // The MVP EH model tracks one in-flight exception record. `landingpad` simply snapshots
        // that record into LLVM's `{ptr, i32}` pair without modeling full personality dispatch.
        let exn = self.eh_ptr_expr(loc)?.cast_to(fields[0].typ().clone());
        let selector = self.eh_selector_expr(loc)?.cast_to(fields[1].typ().clone());
        let result_expr = Expr::struct_expr_from_values(
            result.typ().clone(),
            vec![exn.clone(), selector.clone()],
            self.symbols,
        );
        body.push(Stmt::assign(result.clone(), result_expr, loc));
        // The pad has caught the exception: calls in it must not see it in flight. `resume` and
        // `__cxa_rethrow` raise it again from the record.
        body.push(Stmt::assign(
            self.eh_active_expr(loc)?,
            Expr::bool_false(),
            loc,
        ));
        self.aggregates
            .insert(instruction.as_value_ref() as usize, vec![exn, selector]);
        Ok(())
    }

    fn lower_resume(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let exception = self.lower_operand(instruction, 0)?;
        let exn = self.project_aggregate_value(exception.clone(), &[0])?;
        let selector = self.project_aggregate_value(exception, &[1])?;
        self.raise_exception(exn, selector, body, loc)?;
        body.push(self.unwind_out_of_function(loc)?);
        Ok(())
    }

    fn try_lower_inline_asm_call(
        &mut self,
        instruction: InstructionValue<'ctx>,
        raw_callee: LLVMValueRef,
        body: &mut Vec<Stmt>,
    ) -> Result<bool> {
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if unsafe { LLVMIsAInlineAsm(raw_callee) }.is_null() {
            return Ok(false);
        }

        let metadata = super::asm_manifest::decode_inline_asm(raw_callee)?;
        let loc = self.instruction_location(instruction);
        // An explicit model wins even over an empty template, so users can model barriers.
        if self.try_lower_inline_asm_model(instruction, &metadata, body, loc)? {
            return Ok(true);
        }
        if super::asm_manifest::is_elided_barrier(instruction, &metadata) {
            // Empty inline asm, including comment-only compiler barriers, is not a stateful
            // machine instruction. Lowering it away keeps verifier state unchanged without
            // pretending to understand real target assembly.
            if !instruction.get_type().is_void_type() {
                let value = self.lower_operand(instruction, 0)?;
                self.assign_result(instruction, body, value)?;
            }
            return Ok(true);
        }
        Err(self.unsupported_inline_asm(instruction, loc))
    }

    /// Redirect one inline-assembly site to its compiled model, if one matches.
    fn try_lower_inline_asm_model(
        &mut self,
        instruction: InstructionValue<'ctx>,
        metadata: &super::asm_manifest::InlineAsmMetadata,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<bool> {
        // Skip the signature lookup when no rule could match this template in this function, which
        // is the common case and keeps unmodelled assembly on the direct fail-closed path. The
        // metadata itself is decoded once by the caller and shared with manifest generation.
        let function_name = self.function_name.clone();
        if !self.contracts.inline_asm_models().any(|mapping| {
            mapping
                .function
                .as_deref()
                .is_none_or(|qualified| qualified == function_name)
                && mapping.same_assembly(
                    &metadata.asm,
                    &metadata.constraints,
                    metadata.dialect,
                    metadata.side_effects,
                    metadata.align_stack,
                )
        }) {
            return Ok(false);
        }
        let signature = super::asm_manifest::inline_asm_signature(instruction)?;
        let site = InlineAsmSite {
            asm: &metadata.asm,
            constraints: &metadata.constraints,
            dialect: metadata.dialect,
            side_effects: metadata.side_effects,
            align_stack: metadata.align_stack,
            function: &function_name,
            signature: &signature,
        };
        let Some(mapping) = self.contracts.inline_asm_model(&site) else {
            return Ok(false);
        };
        if mapping.model == self.function_name {
            anyhow::bail!(
                "inline asm model `{}` recursively matches assembly in its own body",
                mapping.model
            );
        }
        if metadata.can_unwind {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::InlineAsm,
                format!(
                    "inline asm model `{}` cannot replace unwind-capable assembly in {}",
                    mapping.model, self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into());
        }
        // SAFETY: `instruction` is a call, invoke, or callbr (`CallBase`), as
        // `LLVMGetNumArgOperands` requires.
        let arg_count = unsafe { LLVMGetNumArgOperands(instruction.as_value_ref()) };
        let arguments = (0..arg_count)
            .map(|index| self.lower_operand(instruction, index))
            .collect::<Result<Vec<_>>>()?;
        let function = self.function_expr(&mapping.model, loc)?;
        self.validate_inline_asm_model_signature(
            instruction,
            &mapping.model,
            &function,
            &arguments,
        )?;
        self.emit_call_result(instruction, function, arguments, body, loc)?;
        self.report.inline_asm_model(&site, &mapping.model);
        Ok(true)
    }

    fn unsupported_inline_asm(
        &self,
        instruction: InstructionValue<'ctx>,
        loc: Location,
    ) -> anyhow::Error {
        // Real target assembly may read or mutate memory through constraints and clobbers that
        // are not represented by its LLVM return value. Dropping it is therefore unsound even
        // when the caller permits selected approximations with `--unsound`; always fail closed.
        Diagnostic::unsupported_feature(
            UnsupportedFeature::InlineAsm,
            format!(
                "unsupported inline asm {} in {}",
                match instruction.get_opcode() {
                    InstructionOpcode::CallBr => "callbr",
                    _ => "call",
                },
                self.function_name
            ),
        )
        .with_symbol(self.function_name.clone())
        .with_location(loc)
        .into()
    }

    fn nondeterministic_branches(&self, mut branches: Vec<Stmt>, loc: Location) -> Result<Stmt> {
        let mut branch = branches
            .pop()
            .ok_or_else(|| self.unsupported_control_flow("callbr has no successors", loc))?;
        while let Some(candidate) = branches.pop() {
            branch = Stmt::if_then_else(Expr::nondet(Type::bool()), candidate, Some(branch), loc);
        }
        Ok(branch)
    }

    fn cast_call_arguments(
        &self,
        function: &Expr,
        args: Vec<Expr>,
        loc: Location,
    ) -> Result<Vec<Expr>> {
        let typ = function.typ();
        let parameters = typ.parameters().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("callee in {} is not a function", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
        })?;
        let arity_ok = if typ.is_variadic_code() {
            args.len() >= parameters.len()
        } else {
            args.len() == parameters.len()
        };
        let mm = self.symbols.machine_model();
        if !arity_ok
            || !parameters.iter().zip(&args).all(|(param, arg)| {
                crate::contracts::inject::types_are_call_compatible(arg.typ(), param.typ(), mm)
            })
        {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "incompatible call argument signature in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into());
        }
        Ok(Expr::cast_arguments_to_target_equivalent_function_parameter_types(function, args, mm))
    }

    /// Annotate a constant argument equal to `sizeof(T)` with `T`, when the call's result is known
    /// to point to a non-packed struct `T`.
    ///
    /// CBMC gives a heap object the type annotated on its size, as its C front end does for
    /// `malloc(sizeof(T))`, and splits a struct-typed object into per-field symbols; otherwise the
    /// object is a byte array, which CBMC splits only up to `--max-field-sensitivity-array-size`.
    /// Constant propagation carries the annotation through allocation wrappers into the allocator;
    /// everything else ignores it.
    fn annotate_allocation_size(
        &self,
        instruction: InstructionValue<'ctx>,
        arguments: Vec<Expr>,
    ) -> Vec<Expr> {
        let Some(pointee) = self
            .types
            .pointer_pointee(instruction.as_value_ref() as usize)
            .filter(|pointee| {
                // CBMC (through at least 6.11.0) drops bytes of a store that straddles an
                // unaligned member of a packed struct object; a byte array has no such members.
                pointee.is_struct_tag()
                    && !self.types.is_packed_struct(pointee)
                    && pointee
                        .tag()
                        .and_then(|tag| self.symbols.lookup(tag))
                        .is_some_and(|symbol| symbol.typ.is_struct())
            })
        else {
            return arguments;
        };
        let size = BigInt::from(pointee.sizeof(self.symbols));
        // Rebuild a cast constant in the parameter type: CBMC folds the cast into a fresh constant,
        // which would drop the annotation.
        arguments
            .into_iter()
            .map(|arg| {
                let value = match arg.value() {
                    ExprValue::Typecast(inner) => inner.int_constant_value(),
                    _ => arg.int_constant_value(),
                };
                match value {
                    Some(value) if value == size && arg.typ().is_integer() => {
                        Expr::int_constant(value, arg.typ().clone())
                            .with_location(*arg.location())
                            .with_size_of_annotation(pointee.clone())
                    }
                    _ => arg,
                }
            })
            .collect()
    }

    fn emit_call_result(
        &mut self,
        instruction: InstructionValue<'ctx>,
        function: Expr,
        arguments: Vec<Expr>,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        let arguments = self.cast_call_arguments(&function, arguments, loc)?;
        let arguments = self.annotate_allocation_size(instruction, arguments);
        // An unused result of an indirect call gets no left-hand side either: CBMC's
        // function-pointer removal admits a void candidate only for a call without one.
        let indirect = !matches!(function.value(), ExprValue::Symbol { .. });
        if instruction.get_type().is_void_type()
            || (indirect && instruction.get_first_use().is_none())
        {
            body.push(Stmt::function_call(None, function, arguments, loc));
            return Ok(());
        }

        let result = self.declare_instruction_result(instruction)?;
        let return_type = function.typ().return_type().cloned().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "callee in {} does not have a return type",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
        })?;
        // CBMC (as of 6.11) leaves any `c_bool` in a bodiless callee's nondet return value
        // unconstrained, unlike its own `nondet_*` and entry-argument nondets, so an `i1` could be
        // true for a branch and not equal `true`. Normalizing is idempotent, so a CBMC that fixes
        // this inconsistency stays correct.
        let calls_extern = match function.value() {
            ExprValue::Symbol { identifier } => self
                .symbols
                .lookup(*identifier)
                .is_none_or(|symbol| symbol.is_extern),
            _ => true,
        };
        let canonicalize = util::contains_c_bool(result.typ(), self.symbols) && calls_extern;
        if result.typ() == &return_type && !canonicalize {
            body.push(Stmt::function_call(Some(result), function, arguments, loc));
            return Ok(());
        }
        if !crate::contracts::inject::return_types_are_call_compatible(
            &return_type,
            result.typ(),
            self.symbols.machine_model(),
        ) {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "incompatible call return signature in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .with_location(loc)
            .into());
        }

        // Preseeded CBMC/library symbols often use C types like `c_int`, while LLVM SSA results
        // are signless integers such as `i32`. Call through the callee-typed temp, then cast once.
        let tmp = self.declare_hidden_local("call_ret", return_type.clone(), loc);
        body.push(Stmt::function_call(
            Some(tmp.clone()),
            function,
            arguments,
            loc,
        ));
        let value = tmp.cast_to(result.typ().clone());
        let value = if canonicalize {
            self.canonical_bools(value)?
        } else {
            value
        };
        body.push(Stmt::assign(result.clone(), value, loc));
        Ok(())
    }

    /// `value` with every `c_bool` component normalized to 0 or 1, as LLVM `i1` requires.
    fn canonical_bools(&self, value: Expr) -> Result<Expr> {
        let typ = value.typ().clone();
        if typ.is_c_bool() {
            return Ok(value.cast_to(Type::bool()).cast_to(typ));
        }
        if !util::contains_c_bool(&typ, self.symbols) {
            return Ok(value);
        }
        let components = self
            .aggregate_components(value)?
            .into_iter()
            .map(|component| self.canonical_bools(component))
            .collect::<Result<_>>()?;
        self.rebuild_aggregate(typ, components)
    }

    fn invoke_args(&mut self, instruction: InstructionValue<'ctx>) -> Result<Vec<Expr>> {
        // SAFETY: `instruction` is an invoke (`CallBase`), as `LLVMGetNumArgOperands` requires.
        (0..unsafe { LLVMGetNumArgOperands(instruction.as_value_ref()) })
            .map(|index| self.lower_operand(instruction, index))
            .collect()
    }

    fn indirect_callee_expr(
        &mut self,
        instruction: InstructionValue<'ctx>,
        raw_callee: LLVMValueRef,
        location: Location,
    ) -> Result<Expr> {
        // SAFETY: `raw_callee` is a call's callee operand, a live pointer (basic-typed) value.
        let callee = self.lower_value(unsafe { BasicValueEnum::new(raw_callee) })?;
        // SAFETY: `instruction` is a `CallBase`, so `LLVMGetCalledFunctionType` returns a function
        // type.
        let function_type = self.types.lower_function(unsafe {
            FunctionType::new(LLVMGetCalledFunctionType(instruction.as_value_ref()))
        })?;
        // LLVM spells indirect callees as pointers to functions; CBMC wants the callee expression
        // itself to have code type, so we cast to the recovered code-pointer type and dereference.
        Ok(callee
            .cast_to(function_type.to_pointer())
            .dereference()
            .with_location(location))
    }

    fn branch_on_exception(
        &mut self,
        predecessor: BasicBlock<'ctx>,
        normal_dest: BasicBlock<'ctx>,
        unwind_dest: BasicBlock<'ctx>,
    ) -> Result<Stmt> {
        self.branch_on_exception_with_normal_stmts(
            predecessor,
            normal_dest,
            unwind_dest,
            Vec::new(),
        )
    }

    fn branch_on_exception_with_normal_stmts(
        &mut self,
        predecessor: BasicBlock<'ctx>,
        normal_dest: BasicBlock<'ctx>,
        unwind_dest: BasicBlock<'ctx>,
        normal_stmts: Vec<Stmt>,
    ) -> Result<Stmt> {
        let loc = self.block_location(normal_dest);
        let active = self.eh_active_expr(loc)?.cast_to(Type::bool());
        let mut stmts = Vec::with_capacity(normal_stmts.len() + 2);
        // EH dispatch mirrors the source structure directly: unwind when an exception is pending,
        // otherwise continue through the normal edge and any post-call contract checks.
        stmts.push(Stmt::if_then_else(
            active,
            self.branch_to(predecessor, unwind_dest)?,
            None,
            loc,
        ));
        stmts.push(self.branch_to_with_stmts(predecessor, normal_dest, normal_stmts)?);
        Ok(Stmt::block(stmts, loc))
    }

    fn lower_requires_helper(
        &mut self,
        contract: &FunctionContract,
        callee_name: &str,
        args: &[Expr],
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        let Some(helper) = contract.requires.as_deref() else {
            return Ok(());
        };
        let cond =
            self.call_contract_helper(helper, args.to_vec(), body, "requires", loc, callee_name)?;
        body.push(Stmt::assume(cond.cast_to(Type::bool()), loc));
        Ok(())
    }

    fn lower_ensures_helper(
        &mut self,
        contract: &FunctionContract,
        callee_name: &str,
        args: &[Expr],
        snapshot: Option<Expr>,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        let Some(helper) = contract.ensures.as_deref() else {
            return Ok(());
        };
        let result = (!instruction.get_type().is_void_type())
            .then(|| self.declare_instruction_result(instruction))
            .transpose()?;
        let helper_args =
            crate::contracts::inject::ensures_arguments(args.to_vec(), snapshot, result);
        let cond =
            self.call_contract_helper(helper, helper_args, body, "ensures", loc, callee_name)?;
        body.push(Stmt::assert(
            cond.cast_to(Type::bool()),
            "contract",
            &format!("ensures for {callee_name}"),
            loc,
        ));
        Ok(())
    }

    /// Capture helper-defined pre-state after `requires` and immediately before the target call.
    /// The returned value is kept in a caller local and later passed to `ensures` after the target
    /// parameters and before the target result.
    fn lower_snapshot_helper(
        &mut self,
        contract: &FunctionContract,
        callee_name: &str,
        args: &[Expr],
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<Option<Expr>> {
        let Some(helper) = contract.snapshot.as_deref() else {
            return Ok(None);
        };
        self.call_contract_helper(helper, args.to_vec(), body, "snapshot", loc, callee_name)
            .map(Some)
    }

    fn call_contract_helper(
        &mut self,
        helper: &str,
        args: Vec<Expr>,
        body: &mut Vec<Stmt>,
        kind: &str,
        loc: Location,
        callee_name: &str,
    ) -> Result<Expr> {
        let function_expr = self.function_expr(helper, loc)?;
        self.validate_helper_arity(helper, function_expr.typ(), args.len(), kind, callee_name)?;
        let result_type = function_expr
            .typ()
            .return_type()
            .cloned()
            .unwrap_or_else(Type::bool);
        if result_type == Type::empty() {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("{kind} helper `{helper}` for `{callee_name}` must return a value"),
            )
            .with_symbol(helper.to_owned())
            .into());
        }
        let result = self.declare_hidden_local(
            &format!("{kind}_{}", util::sanitize_name(callee_name)),
            result_type,
            loc,
        );
        let arguments = self.cast_call_arguments(&function_expr, args, loc)?;
        body.push(Stmt::function_call(
            Some(result.clone()),
            function_expr,
            arguments,
            loc,
        ));
        Ok(result)
    }

    fn validate_helper_arity(
        &self,
        helper: &str,
        helper_type: &Type,
        expected: usize,
        kind: &str,
        callee_name: &str,
    ) -> Result<()> {
        let actual = helper_type.parameters().map_or(0, Vec::len);
        if actual == expected {
            return Ok(());
        }
        Err(Diagnostic::unsupported_feature(
            UnsupportedFeature::Instruction,
            format!(
                "{kind} helper `{helper}` for `{callee_name}` expects {actual} args, got {expected}"
            ),
        )
        .with_symbol(helper.to_owned())
        .into())
    }

    fn try_lower_special_call(
        &mut self,
        instruction: InstructionValue<'ctx>,
        callee_name: &str,
        args: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<bool> {
        if callee_name.starts_with("llvm.")
            && !self.suppress_contracts
            && self.contracts.function(callee_name).is_some()
        {
            // An explicit manifest `model` takes precedence over the built-in lowering.
            return Ok(false);
        }
        if !super::is_reserved(callee_name)
            && !is_rust_panic_symbol(callee_name)
            && super::direct_callee(instruction).is_some_and(|f| f.count_basic_blocks() != 0)
        {
            // The module's own C runtime function (`__assert_fail`, `__cxa_throw`, `memmove`)
            // runs as linked. Rust core panics stay failures: user code cannot define them.
            return Ok(false);
        }
        let loc = self.instruction_location(instruction);
        if callee_name == "__cxa_throw" {
            let exn = args.first().cloned().ok_or_else(|| {
                self.unsupported_intrinsic(callee_name, "missing __cxa_throw exception object")
            })?;
            self.raise_exception(exn, Expr::int_constant(1, Type::c_int()), body, loc)?;
            return Ok(true);
        }

        if callee_name == "__cxa_rethrow" {
            // `eh_ptr` is still the caught exception unless a nested handler ended it, which the
            // single-record model cannot restore.
            let exn = self.eh_ptr_expr(loc)?;
            body.push(Stmt::assert(
                exn.clone().neq(Type::void_pointer().null()),
                "exception",
                "rethrow of a handled exception",
                loc,
            ));
            self.raise_exception(exn, self.eh_selector_expr(loc)?, body, loc)?;
            return Ok(true);
        }

        if callee_name == "__cxa_allocate_exception" {
            self.lower_runtime_call(
                callee_name,
                BuiltinFn::Malloc,
                args.get(0..1).unwrap_or(&[]),
                instruction,
                body,
            )?;
            let result = self.declare_instruction_result(instruction)?;
            // The supported EH subset assumes exception allocation succeeds; a null result would
            // model `throw` as ordinary invalid-pointer execution instead of unwinding.
            body.push(Stmt::assume(
                result
                    .clone()
                    .cast_to(Type::void_pointer())
                    .neq(Type::void_pointer().null()),
                loc,
            ));
            return Ok(true);
        }

        if callee_name == "__cxa_begin_catch" {
            let exn = self.eh_ptr_expr(loc)?;
            self.assign_result(instruction, body, exn)?;
            return Ok(true);
        }

        if callee_name == "__cxa_end_catch" {
            self.clear_exception(body, loc)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.assume") {
            self.lower_assume(callee_name, args, body, loc)?;
            return Ok(true);
        }

        if self.try_lower_cprover_builtin(instruction, callee_name, args, body, loc)? {
            return Ok(true);
        }

        if callee_name == super::OBJECT_UPTO {
            super::object_upto_size(instruction, self.symbols.machine_model().pointer_width)?;
            self.assign_result(instruction, body, args[0].clone())?;
            return Ok(true);
        }

        // Intrinsics that return their first operand unchanged: branch weights, invariant-group
        // and source annotations, a reassociation barrier, a renaming copy, and the address of a
        // thread-local global (CBMC resolves the symbol to the current thread's copy).
        if [
            "llvm.expect.",
            "llvm.launder.invariant.group.",
            "llvm.strip.invariant.group.",
            "llvm.ptr.annotation.",
            "llvm.annotation.",
            "llvm.arithmetic.fence.",
            "llvm.ssa.copy.",
            "llvm.threadlocal.address.",
        ]
        .iter()
        .any(|prefix| callee_name.starts_with(prefix))
        {
            let value = args
                .first()
                .cloned()
                .ok_or_else(|| self.unsupported_intrinsic(callee_name, "missing operand"))?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if matches!(
            callee_name,
            "llvm.allow.ubsan.check" | "llvm.experimental.widenable.condition"
        ) {
            // The compiler may choose either answer at each call, so cover both.
            let typ = self.types.lower_instruction_result(instruction)?;
            let value = util::nondet_expr(typ, self.symbols);
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.objectsize.") {
            // LLVM always permits the unknown answer: 0 for a minimum (the `i1` at operand 1),
            // all ones for a maximum.
            let typ = self.types.lower_instruction_result(instruction)?;
            if !typ.is_integer() || typ.is_c_bool() {
                return Err(self
                    .unsupported_intrinsic(callee_name, "expects an integer result")
                    .into());
            }
            let zero = Expr::int_constant(0, typ);
            let value = if self.intrinsic_flag(callee_name, args)? {
                zero
            } else {
                zero.bitnot()
            };
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.ctpop") {
            let value = self.lower_int_unary(callee_name, args, Expr::popcount)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        let leading = callee_name.starts_with("llvm.ctlz");
        if leading || callee_name.starts_with("llvm.cttz") {
            let value = self.lower_count_zeros(callee_name, args, leading)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.is.constant") {
            let value = instruction
                .get_operand(0)
                .and_then(|operand| operand.value())
                .ok_or_else(|| {
                    self.unsupported_intrinsic(callee_name, "missing is.constant argument")
                })?;
            // The intrinsic asks about LLVM's notion of manifest const-ness, not whether the
            // lowered GOTO expression happened to fold to a literal after translation.
            self.assign_result(instruction, body, Expr::bool_constant(value.is_const()))?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.abs") {
            let value = self.lower_abs(callee_name, args)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.bswap") {
            let value = self.lower_int_unary(callee_name, args, Expr::bswap)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.bitreverse") {
            // `i1` lowers to 8-bit `c_bool`; reversing one bit is the identity, whereas reversing
            // the byte would move the value bit to bit 7.
            let value = self.lower_int_unary(callee_name, args, |value| {
                if value.typ().is_c_bool() {
                    value
                } else {
                    value.bitreverse()
                }
            })?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if let Some(is_left) = if callee_name.starts_with("llvm.fshl") {
            Some(true)
        } else if callee_name.starts_with("llvm.fshr") {
            Some(false)
        } else {
            None
        } {
            self.lower_funnel_shift_intrinsic(is_left, callee_name, instruction, args, body)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.umin")
            || callee_name.starts_with("llvm.umax")
            || callee_name.starts_with("llvm.smin")
            || callee_name.starts_with("llvm.smax")
        {
            self.lower_minmax_intrinsic(callee_name, instruction, args, body)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.ucmp.") || callee_name.starts_with("llvm.scmp.") {
            self.lower_three_way_cmp_intrinsic(callee_name, instruction, args, body)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.experimental.cttz.elts.") {
            let value = self.lower_cttz_elts(callee_name, instruction, args)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.vector.reduce.") {
            self.lower_vector_reduce_intrinsic(callee_name, instruction, args, body)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.uadd.sat")
            || callee_name.starts_with("llvm.usub.sat")
            || callee_name.starts_with("llvm.sadd.sat")
            || callee_name.starts_with("llvm.ssub.sat")
        {
            self.lower_saturating_intrinsic(callee_name, instruction, args, body)?;
            return Ok(true);
        }

        if let Some(signed) = if callee_name.starts_with("llvm.fptosi.sat.") {
            Some(true)
        } else if callee_name.starts_with("llvm.fptoui.sat.") {
            Some(false)
        } else {
            None
        } {
            let [value] = args else {
                return Err(self
                    .unsupported_intrinsic(callee_name, "expects one operand")
                    .into());
            };
            let target = self.types.lower_instruction_result(instruction)?;
            let value = match target.base_type() {
                Some(lane) if target.is_vector() => self.map_lanes(&target, |i| {
                    self.fp_to_int(
                        signed,
                        self.aggregate_component(value.clone(), i)?,
                        lane,
                        true,
                    )
                })?,
                _ => self.fp_to_int(signed, value.clone(), &target, true)?,
            };
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.fmuladd.")
            && !self.fuses_fmuladd()
            && let [a, b, c] = args
            && {
                let typ = a.typ();
                let lane = typ.base_type().filter(|_| typ.is_vector()).unwrap_or(typ);
                lane.is_float() || lane.is_double()
            }
        {
            // GOTO float arithmetic is lane-wise on vectors, as for `fmul`/`fadd`.
            let value = a.clone().mul(b.clone()).plus(c.clone());
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.is.fpclass.") {
            let target = self.types.lower_instruction_result(instruction)?;
            let value = self.lower_is_fpclass(callee_name, args, &target)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if let Some((max, num)) = callee_name
            .strip_prefix("llvm.")
            .and_then(|name| name.split('.').next())
            .and_then(|name| match name {
                "maximum" => Some((true, false)),
                "minimum" => Some((false, false)),
                "maximumnum" => Some((true, true)),
                "minimumnum" => Some((false, true)),
                _ => None,
            })
        {
            let value = self.lower_fminimum_maximum(callee_name, max, num, args)?;
            self.assign_result(instruction, body, value)?;
            return Ok(true);
        }

        if let Some((double_fn, float_fn)) = self.float_builtin(callee_name) {
            self.lower_float_builtin_call(
                callee_name,
                args,
                instruction,
                body,
                double_fn,
                float_fn,
            )?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.sadd.with.overflow")
            || callee_name.starts_with("llvm.uadd.with.overflow")
        {
            self.lower_overflow_intrinsic(
                callee_name,
                instruction,
                args,
                body,
                Expr::add_overflow_result,
                callee_name.starts_with("llvm.s"),
            )?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.ssub.with.overflow")
            || callee_name.starts_with("llvm.usub.with.overflow")
        {
            self.lower_overflow_intrinsic(
                callee_name,
                instruction,
                args,
                body,
                Expr::sub_overflow_result,
                callee_name.starts_with("llvm.s"),
            )?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.smul.with.overflow")
            || callee_name.starts_with("llvm.umul.with.overflow")
        {
            self.lower_overflow_intrinsic(
                callee_name,
                instruction,
                args,
                body,
                Expr::mul_overflow_result,
                callee_name.starts_with("llvm.s"),
            )?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.umulh.") || callee_name.starts_with("llvm.smulh.") {
            self.lower_mulh_intrinsic(
                callee_name,
                instruction,
                args,
                body,
                callee_name.starts_with("llvm.s"),
            )?;
            return Ok(true);
        }

        if let Some((property, message)) = failure_hook(callee_name) {
            // `__assert_fail(assertion, file, line, function)`: report the assertion text.
            let message = (callee_name == "__assert_fail")
                .then(|| self.constant_string_operand(instruction, 0))
                .flatten()
                .unwrap_or_else(|| message.to_owned());
            body.push(Stmt::assert_false(property, &message, loc));
            return Ok(true);
        }

        if callee_name.starts_with("llvm.memcmp") {
            self.lower_builtin_call(
                BuiltinFn::Memcmp,
                args.get(0..3).unwrap_or(&[]),
                instruction,
                body,
            )?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.memcpy") {
            if self.is_zero_length_memory_intrinsic(args) {
                return Ok(true);
            }
            // LLVM allows `src == dst` (clang emits it for `*p = *p;`), while C `memcpy` forbids
            // any overlap. So check only the partial overlap LLVM also forbids, and copy with
            // CBMC's `memmove`, which is its `memcpy` minus the overlap check. Guarding the call
            // on `dst != src` instead would be a branch symex cannot decide when it does not know
            // `dst`, merging both outcomes into every later read of `dst`'s object.
            let [dst, src, len, ..] = args else {
                return Err(self
                    .unsupported_intrinsic(callee_name, "missing memcpy operands")
                    .with_location(loc)
                    .into());
            };
            let bytes = Type::unsigned_int(8).to_pointer();
            let (dst, src) = (
                dst.clone().cast_to(bytes.clone()),
                src.clone().cast_to(bytes),
            );
            let len = len.clone().cast_to(Type::size_t());
            let disjoint = dst
                .clone()
                .same_object(src.clone())
                .not()
                .or(dst.clone().eq(src.clone()))
                .or(src.clone().ge(dst.clone().plus(len.clone())))
                .or(dst.ge(src.plus(len)));
            let overlap = Stmt::assert(disjoint, "precondition", "memcpy src/dst overlap", loc);
            let args = &args[..3];
            self.lower_memory_intrinsic(
                callee_name,
                BuiltinFn::Memmove,
                args,
                Some(overlap),
                instruction,
                body,
            )?;
            return Ok(true);
        }

        for (prefix, builtin) in [
            ("llvm.memmove", BuiltinFn::Memmove),
            ("llvm.memset", BuiltinFn::Memset),
        ] {
            if callee_name.starts_with(prefix) {
                if !self.is_zero_length_memory_intrinsic(args) {
                    let args = args.get(0..3).unwrap_or(&[]);
                    self.lower_memory_intrinsic(
                        callee_name,
                        builtin,
                        args,
                        None,
                        instruction,
                        body,
                    )?;
                }
                return Ok(true);
            }
        }

        if callee_name.starts_with("llvm.stacksave") {
            // Opaque scope token used only by stackrestore; null keeps the SSA value defined.
            self.assign_result(instruction, body, Type::void_pointer().null())?;
            return Ok(true);
        }

        if callee_name.starts_with("llvm.stackrestore") {
            let Some(save) = instruction
                .get_operand(0)
                .and_then(|op| op.value())
                .and_then(analysis::stack_save)
            else {
                return Err(self
                    .unsupported_intrinsic(callee_name, "operand is not a known llvm.stacksave")
                    .with_location(loc)
                    .into());
            };
            // Kill every dynamic `alloca` that may run between `save` and this restore: killing
            // one that did not only adds false alarms, while missing one would hide a use after
            // the restore.
            let allocas = self.function.get_basic_blocks().into_iter();
            let allocas = allocas
                .flat_map(|block| block.get_instructions())
                .filter(|&i| {
                    analysis::is_dynamic_alloca(i)
                        && analysis::runs_between(save, i, instruction)
                        && analysis::runs_between(i, instruction, save)
                });
            for alloca in allocas.collect::<Vec<_>>() {
                let Some(slot) = self.alloca_slots.get(&(alloca.as_value_ref() as usize)) else {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "lowered before an alloca it frees")
                        .with_location(loc)
                        .into());
                };
                body.push(Stmt::dead(slot.clone(), loc));
            }
            return Ok(true);
        }

        if callee_name.starts_with("llvm.lifetime.start") {
            // The object starts out poison, so havoc it: stack coloring may have reused the slot
            // since an earlier `lifetime.end`. The pointer is the last argument.
            // SAFETY: `instruction` is a call or invoke (`CallBase`), as `LLVMGetNumArgOperands`
            // requires.
            let ptr = unsafe { LLVMGetNumArgOperands(instruction.as_value_ref()) }
                .checked_sub(1)
                .and_then(|index| instruction.get_operand(index))
                .and_then(|op| op.value());
            // SAFETY: `LLVMIsUndef` accepts any value.
            if ptr.is_some_and(|ptr| unsafe { LLVMIsUndef(ptr.as_value_ref()) } != 0) {
                return Ok(true);
            }
            let Some(slot) = ptr
                .and_then(|ptr| ptr.as_instruction_value())
                .filter(|&alloca| {
                    alloca.get_opcode() == InstructionOpcode::Alloca
                        && !analysis::is_dynamic_alloca(alloca)
                })
                .and_then(|alloca| self.alloca_slots.get(&(alloca.as_value_ref() as usize)))
            else {
                return Err(self
                    .unsupported_intrinsic(callee_name, "operand is not a lowered static alloca")
                    .with_location(loc)
                    .into());
            };
            let value = util::nondet_expr(slot.typ().clone(), self.symbols);
            body.push(Stmt::assign(slot.clone(), value, loc));
            return Ok(true);
        }
        if callee_name.starts_with("llvm.lifetime.end") {
            // Accesses after the end stay undetected: the object lives until function return.
            return Ok(true);
        }

        // Invariant regions are dropped like lifetime markers: a write inside one is undefined
        // behavior that goes undetected. The region handle only feeds `llvm.invariant.end`.
        if callee_name.starts_with("llvm.invariant.start.") {
            self.assign_result(instruction, body, Type::void_pointer().null())?;
            return Ok(true);
        }
        if callee_name.starts_with("llvm.invariant.end.") {
            return Ok(true);
        }

        if Self::is_hint(callee_name, args) {
            return Ok(true);
        }

        if self.unsound.contains(UnsoundFeature::VarArgs)
            && (callee_name.starts_with("llvm.va_start")
                || callee_name.starts_with("llvm.va_end")
                || callee_name.starts_with("llvm.va_copy"))
        {
            // This is intentionally gated behind `--unsound`: variadic bodies that touch
            // `va_list` stay underconstrained until we model its target ABI precisely.
            self.report.approximation(
                UnsoundFeature::VarArgs,
                callee_name,
                Some(&self.function_name),
                &loc,
            );
            return Ok(true);
        }

        if callee_name.starts_with("llvm.") {
            return Err(self
                .unsupported_intrinsic(
                    callee_name,
                    format!("unsupported intrinsic call to {callee_name}"),
                )
                .with_location(loc)
                .into());
        }

        Ok(false)
    }

    /// Whether a call is a performance hint or marker, with no effect on program state: lowering it to a
    /// no-op is sound. Prefetches and cache touches never fault, so their pointer is not checked.
    /// Barriers, cache maintenance (which can fault or discard data), and waits that return a
    /// value are deliberately absent.
    fn is_hint(callee_name: &str, args: &[Expr]) -> bool {
        match callee_name {
            "llvm.donothing"
            | "llvm.sideeffect"
            | "llvm.x86.sse2.pause"
            | "llvm.x86.prefetchrs"
            | "llvm.riscv.pause"
            | "llvm.aarch64.prefetch"
            | "llvm.aarch64.prefetch.ir"
            | "llvm.aarch64.range.prefetch"
            | "llvm.ppc.dcbt"
            | "llvm.ppc.dcbtst"
            | "llvm.ppc.dcbtt"
            | "llvm.ppc.dcbtstt"
            | "llvm.ppc.dcbt.with.hint"
            | "llvm.ppc.dcbtst.with.hint"
            | "llvm.pseudoprobe" => true,
            // `hint #n`: only NOP, YIELD, WFE, WFI (which may wake spuriously), SEV and SEVL;
            // other immediates include instructions with effects (e.g. pointer authentication).
            "llvm.aarch64.hint" | "llvm.arm.hint" => args
                .first()
                .and_then(Expr::int_constant_value)
                .is_some_and(|n| (BigInt::from(0u8)..=BigInt::from(5u8)).contains(&n)),
            name => name.starts_with("llvm.prefetch.") || name.starts_with("llvm.var.annotation."),
        }
    }

    fn is_zero_length_memory_intrinsic(&self, args: &[Expr]) -> bool {
        // LLVM memory intrinsics are defined as no-ops when `len == 0`, even if the pointer
        // operands are null or otherwise invalid. CBMC's C library preconditions reject those
        // pointers before considering the zero length, so keep zero-length intrinsics in LLVM
        // space and drop them here.
        args.get(2)
            .and_then(Expr::int_constant_value)
            .is_some_and(|len| len == 0.into())
    }

    /// `llvm.cttz` (`leading == false`) or `llvm.ctlz`.
    ///
    /// The `i1` flag is LLVM's `is_zero_poison`. When set, a zero input yields poison, which is
    /// modelled as nondet like other poison sources; an assertion would misfire on the common
    /// `x == 0 ? width : cttz(x, true)` pattern. Otherwise a zero input yields the bit width,
    /// which is CBMC's result when zero is permitted.
    fn lower_count_zeros(&self, callee_name: &str, args: &[Expr], leading: bool) -> Result<Expr> {
        let zero_is_poison = self.intrinsic_flag(callee_name, args)?;
        self.lower_int_unary(callee_name, args, |value| {
            // `i1` lowers to 8-bit `c_bool`; count over a 1-bit bitvector so the width is 1.
            let value = if value.typ().is_c_bool() {
                value.cast_to(Type::unsigned_int(1_u32))
            } else {
                value
            };
            let is_zero = value.clone().eq(value.typ().zero());
            let count = if leading {
                value.ctlz(true)
            } else {
                value.cttz(true)
            };
            if zero_is_poison {
                is_zero.ternary(self.poison(count.typ().clone()), count)
            } else {
                count
            }
        })
    }

    /// `llvm.abs`. The `i1` flag is LLVM's `is_int_min_poison`; INT_MIN otherwise wraps to
    /// itself.
    ///
    /// Lanes are unsigned bitvectors (and `i1` is handled mod 2 by `int_arith`), so with
    /// `neg = 0 - x` the result is `neg < x ? neg : x`: for negative `x` the wrapped negation is
    /// the smaller value, and INT_MIN is the only nonzero `x` with `neg == x`.
    fn lower_abs(&self, callee_name: &str, args: &[Expr]) -> Result<Expr> {
        let int_min_is_poison = self.intrinsic_flag(callee_name, args)?;
        self.lower_int_unary(callee_name, args, |value| {
            let zero = value.typ().zero();
            let neg = Self::int_arith(InstructionOpcode::Sub, zero.clone(), value.clone());
            let abs = neg
                .clone()
                .lt(value.clone())
                .ternary(neg.clone(), value.clone());
            if int_min_is_poison {
                let is_min = neg.eq(value.clone()).and(value.neq(zero));
                is_min.ternary(self.poison(abs.typ().clone()), abs)
            } else {
                abs
            }
        })
    }

    /// The constant `i1` flag at operand 1: `is_zero_poison` of `llvm.cttz`/`llvm.ctlz`,
    /// `is_int_min_poison` of `llvm.abs`, and `min` of `llvm.objectsize`.
    fn intrinsic_flag(&self, callee_name: &str, args: &[Expr]) -> Result<bool> {
        let flag = args
            .get(1)
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "missing flag operand"))?;
        if let Some(flag) = flag.int_constant_value() {
            return Ok(flag != 0.into());
        }
        match flag.value() {
            cprover_bindings::goto_program::ExprValue::BoolConstant(value)
            | cprover_bindings::goto_program::ExprValue::CBoolConstant(value) => Ok(*value),
            _ => Err(self
                .unsupported_intrinsic(callee_name, "non-constant flag operand")
                .into()),
        }
    }

    /// Whether `llvm.fmuladd` rounds once (`fma`) rather than after both the multiply and the add.
    ///
    /// LangRef leaves the choice to the code generator, so match it: x86 fuses only when the
    /// function has the FMA target feature; AArch64 always does, and other targets are assumed to.
    fn fuses_fmuladd(&self) -> bool {
        if !matches!(
            self.symbols.machine_model().architecture.as_str(),
            "x86_64" | "i386" | "i686"
        ) {
            return true;
        }
        self.function
            .get_string_attribute(AttributeLoc::Function, "target-features")
            .is_some_and(|features| {
                features
                    .get_string_value()
                    .to_bytes()
                    .split(|&b| b == b',')
                    .any(|feature| feature == b"+fma")
            })
    }

    /// `llvm.maximum` (`max`) or `llvm.minimum`, lane-wise for vectors; `num` selects
    /// `llvm.maximumnum`/`llvm.minimumnum`.
    ///
    /// Unlike `fmax`/`fmin` (`llvm.maxnum`/`llvm.minnum`), these order -0 below +0. Equal operands
    /// differ only in that sign, read from the sign bit. `maximum`/`minimum` return NaN if either
    /// operand is NaN; the `num` variants return the other operand (NaN only if both are). A NaN
    /// result is always quiet.
    fn lower_fminimum_maximum(
        &self,
        callee_name: &str,
        max: bool,
        num: bool,
        args: &[Expr],
    ) -> Result<Expr> {
        let [lhs, rhs] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        let typ = lhs.typ();
        let lane = typ.base_type().filter(|_| typ.is_vector()).unwrap_or(typ);
        let (bits, mantissa) = match lane {
            Type::Float => (32_u64, 23),
            Type::Double => (64, 52),
            other => {
                return Err(self
                    .unsupported_intrinsic(callee_name, format!("unsupported operand {other:?}"))
                    .into());
            }
        };
        let int = Type::signed_int(bits);
        let negative = |x: Expr| x.transmute_to(int.clone(), self.symbols).lt(int.zero());
        // A NaN result is quiet (LangRef): set the quiet bit of a passed-through NaN operand.
        let quiet = |x: Expr| {
            x.transmute_to(int.clone(), self.symbols)
                .bitor(Expr::int_constant(1_i64 << (mantissa - 1), int.clone()))
                .transmute_to(lane.clone(), self.symbols)
        };
        self.zip_lanes(typ, lhs, rhs, |a, b| {
            let tie = if max {
                negative(a.clone()).ternary(b.clone(), a.clone())
            } else {
                negative(a.clone()).ternary(a.clone(), b.clone())
            };
            let ordered = if max {
                a.clone().gt(b.clone())
            } else {
                a.clone().lt(b.clone())
            };
            let pick = ordered.ternary(a.clone(), b.clone());
            let pick = a.clone().feq(b.clone()).ternary(tie, pick);
            let pick = b
                .clone()
                .is_nan()
                .ternary(if num { a.clone() } else { quiet(b.clone()) }, pick);
            let on_a_nan = if num {
                b.clone().is_nan().ternary(quiet(b.clone()), b)
            } else {
                quiet(a.clone())
            };
            a.is_nan().ternary(on_a_nan, pick)
        })
    }

    /// `llvm.is.fpclass`: whether the operand is in any class of the constant mask, lane-wise for
    /// vectors. Mask bits 0..9 are sNaN, qNaN, -inf, -normal, -subnormal, -zero, +zero,
    /// +subnormal, +normal, +inf; each is decided from the IEEE bit fields.
    fn lower_is_fpclass(&self, callee_name: &str, args: &[Expr], target: &Type) -> Result<Expr> {
        let [value, mask] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        let mask = mask
            .int_constant_value()
            .and_then(|mask| u32::try_from(mask).ok())
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "non-constant class mask"))?;
        let typ = value.typ();
        let (bits, mantissa) = match typ.base_type().filter(|_| typ.is_vector()).unwrap_or(typ) {
            Type::Float => (32_u32, 23_u32),
            Type::Double => (64, 52),
            other => {
                return Err(self
                    .unsupported_intrinsic(callee_name, format!("unsupported operand {other:?}"))
                    .into());
            }
        };
        let uint = Type::unsigned_int(bits);
        let constant = |c: u64| Expr::int_constant(c, uint.clone());
        let classify = |x: Expr| {
            let x = x.transmute_to(uint.clone(), self.symbols);
            let exp_max = (1_u64 << (bits - 1 - mantissa)) - 1;
            let exp = x
                .clone()
                .lshr(constant(mantissa.into()))
                .bitand(constant(exp_max));
            let frac = x.clone().bitand(constant((1_u64 << mantissa) - 1));
            let quiet = x.clone().bitand(constant(1_u64 << (mantissa - 1)));
            let neg = x.ge(constant(1_u64 << (bits - 1)));
            let (exp_zero, exp_ones) = (
                exp.clone().eq(constant(0)),
                exp.clone().eq(constant(exp_max)),
            );
            let frac_zero = frac.clone().eq(constant(0));
            let nan = exp_ones.clone().and(frac_zero.clone().not());
            let inf = exp_ones.clone().and(frac_zero.clone());
            let normal = exp_zero.clone().not().and(exp_ones.not());
            let subnormal = exp_zero.clone().and(frac_zero.clone().not());
            let zero = exp_zero.and(frac_zero);
            let unsigned = [
                nan.clone().and(quiet.clone().eq(constant(0))),
                nan.and(quiet.neq(constant(0))),
            ];
            let signed = [inf, normal, subnormal, zero];
            let classes = unsigned
                .into_iter()
                .chain(signed.iter().map(|c| neg.clone().and(c.clone())))
                .chain(
                    signed
                        .iter()
                        .rev()
                        .map(|c| neg.clone().not().and(c.clone())),
                );
            classes
                .enumerate()
                .filter(|(bit, _)| mask & (1 << bit) != 0)
                .map(|(_, class)| class)
                .reduce(Expr::or)
                .unwrap_or_else(Expr::bool_false)
        };
        match target.base_type() {
            Some(lane) if target.is_vector() => self.map_lanes(target, |i| {
                Ok(classify(self.aggregate_component(value.clone(), i)?).cast_to(lane.clone()))
            }),
            _ => Ok(classify(value.clone())),
        }
    }

    fn float_builtin(&self, callee_name: &str) -> Option<(BuiltinFn, BuiltinFn)> {
        // Match through the `.` before the type suffix: bare prefixes would also catch
        // `llvm.roundeven` (as `round`) and `llvm.powi` (as `pow`).
        [
            ("llvm.fabs.", BuiltinFn::Fabs, BuiltinFn::Fabsf),
            ("llvm.floor.", BuiltinFn::Floor, BuiltinFn::Floorf),
            ("llvm.ceil.", BuiltinFn::Ceil, BuiltinFn::Ceilf),
            ("llvm.round.", BuiltinFn::Round, BuiltinFn::Roundf),
            // Non-`strictfp` LLVM assumes round-to-nearest-even, which `nearbyint` then uses.
            (
                "llvm.roundeven.",
                BuiltinFn::Nearbyint,
                BuiltinFn::Nearbyintf,
            ),
            ("llvm.trunc.", BuiltinFn::Trunc, BuiltinFn::Truncf),
            ("llvm.copysign.", BuiltinFn::Copysign, BuiltinFn::Copysignf),
            ("llvm.sqrt.", BuiltinFn::Sqrt, BuiltinFn::Sqrtf),
            ("llvm.pow.", BuiltinFn::Pow, BuiltinFn::Powf),
            ("llvm.powi.", BuiltinFn::Powi, BuiltinFn::Powif),
            ("llvm.exp.", BuiltinFn::Exp, BuiltinFn::Expf),
            ("llvm.exp2.", BuiltinFn::Exp2, BuiltinFn::Exp2f),
            ("llvm.log.", BuiltinFn::Log, BuiltinFn::Logf),
            ("llvm.log2.", BuiltinFn::Log2, BuiltinFn::Log2f),
            ("llvm.log10.", BuiltinFn::Log10, BuiltinFn::Log10f),
            ("llvm.fma.", BuiltinFn::Fma, BuiltinFn::Fmaf),
            ("llvm.fmuladd.", BuiltinFn::Fma, BuiltinFn::Fmaf),
            (
                "llvm.nearbyint.",
                BuiltinFn::Nearbyint,
                BuiltinFn::Nearbyintf,
            ),
            ("llvm.rint.", BuiltinFn::Rint, BuiltinFn::Rintf),
            ("llvm.maxnum.", BuiltinFn::Fmax, BuiltinFn::Fmaxf),
            ("llvm.minnum.", BuiltinFn::Fmin, BuiltinFn::Fminf),
        ]
        .into_iter()
        .find_map(|(prefix, double_builtin, float_builtin)| {
            callee_name
                .starts_with(prefix)
                .then_some((double_builtin, float_builtin))
        })
    }

    fn lower_float_builtin_call(
        &mut self,
        callee_name: &str,
        args: &[Expr],
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
        double_builtin: BuiltinFn,
        float_builtin: BuiltinFn,
    ) -> Result<()> {
        let result_type = self
            .types
            .lower_instruction_result(instruction)
            .map_err(anyhow::Error::from)?;
        let lane = result_type
            .base_type()
            .filter(|_| result_type.is_vector())
            .cloned();
        let scalar = lane.as_ref().unwrap_or(&result_type);
        let builtin = if scalar.is_float() {
            float_builtin
        } else if scalar.is_double() {
            double_builtin
        } else {
            return Err(self
                .unsupported_intrinsic(
                    callee_name,
                    format!(
                        "unsupported floating intrinsic result type {:?}",
                        result_type
                    ),
                )
                .with_location(self.instruction_location(instruction))
                .into());
        };
        let Some(lane) = lane else {
            return self.lower_builtin_call(builtin, args, instruction, body);
        };
        // CBMC's libm builtins are scalar: call one per lane into a temp, then rebuild the vector.
        let loc = self.instruction_location(instruction);
        self.reject_defined_builtin(builtin, loc)?;
        let mut lanes = Vec::new();
        for i in 0..result_type.len().unwrap_or(0) as usize {
            // Scalar operands (the `powi` exponent) apply to every lane.
            let lane_args = args
                .iter()
                .map(|arg| {
                    if arg.typ().is_vector() {
                        self.aggregate_component(arg.clone(), i)
                    } else {
                        Ok(arg.clone())
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            let function = builtin.as_expr().with_location(loc);
            let arguments = Expr::cast_arguments_to_target_equivalent_function_parameter_types(
                &function,
                self.normalize_builtin_args(builtin, &lane_args),
                self.symbols.machine_model(),
            );
            let tmp = self.declare_hidden_local(&format!("{builtin}_lane"), lane.clone(), loc);
            body.push(Stmt::function_call(
                Some(tmp.clone()),
                function,
                arguments,
                loc,
            ));
            lanes.push(tmp);
        }
        let value = self.rebuild_aggregate(result_type, lanes)?;
        self.assign_result(instruction, body, value)
    }

    /// Call the module's definition of a runtime function `callee_name` lowers to, if any (see
    /// `runtime_callees`), and CBMC's `builtin` model otherwise.
    fn lower_runtime_call(
        &mut self,
        callee_name: &str,
        builtin: BuiltinFn,
        args: &[Expr],
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let Some(target) = self.defined_runtime_callee(callee_name) else {
            return self.lower_builtin_call(builtin, args, instruction, body);
        };
        if target == self.function_name {
            // The compiler may lower a `memcpy` loop to `llvm.memcpy`; calling back would recurse.
            return Err(self
                .unsupported_intrinsic(callee_name, format!("call inside `{target}` would recurse"))
                .with_location(loc)
                .into());
        }
        if self.replacement_symbol(target).is_some() || self.contracts.function(target).is_some() {
            // Contracts and models apply at direct call sites only.
            return Err(self
                .unsupported_intrinsic(callee_name, format!("`{target}` has a contract"))
                .with_location(loc)
                .into());
        }
        let function = self.function_expr(target, loc)?;
        // The definition matches the model's C signature, e.g. `memset`'s `int` fill value where
        // the intrinsic passes an `i8`.
        let params = function.typ().parameters().into_iter().flatten();
        let args = (args.iter().zip(params))
            .map(|(arg, param)| arg.clone().cast_to(param.typ().clone()))
            .collect();
        self.emit_call_result(instruction, function, args, body, loc)
    }

    /// The module's definition of a runtime function `callee_name` lowers to, if any.
    fn defined_runtime_callee(&self, callee_name: &str) -> Option<&'static str> {
        (super::runtime_callees(callee_name).iter().copied()).find(|name| self.module_defines(name))
    }

    /// Lower `llvm.memcpy`/`memmove`/`memset` with an optional pre-call `check`.
    ///
    /// A module definition runs unconditionally, matching compiled code. CBMC's C models check
    /// their pointers even at length zero (as C17 does), whereas LLVM's intrinsics are no-ops, so
    /// the model and `check` run only when `len != 0`.
    fn lower_memory_intrinsic(
        &mut self,
        callee_name: &str,
        builtin: BuiltinFn,
        args: &[Expr],
        check: Option<Stmt>,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let Some(len) = args.get(2) else {
            return Err(self
                .unsupported_intrinsic(callee_name, "missing length operand")
                .with_location(loc)
                .into());
        };
        if self.integer_width(len.typ())? > self.symbols.machine_model().pointer_width {
            // Narrowing it to `size_t` would wrap, hiding the out-of-bounds copy it implies.
            return Err(self
                .unsupported_intrinsic(callee_name, "length wider than size_t")
                .with_location(loc)
                .into());
        }
        // CBMC's models take a `size_t` length; a narrower one, `i1` included, zero-extends.
        let mut args = args.to_vec();
        args[2] = len.clone().cast_to(Type::size_t());
        let args = &args[..];
        let mut guarded: Vec<Stmt> = check.into_iter().collect();
        if self.defined_runtime_callee(callee_name).is_some() {
            push_if_nonzero(body, len, guarded, loc);
            return self.lower_runtime_call(callee_name, builtin, args, instruction, body);
        }
        self.lower_builtin_call(builtin, args, instruction, &mut guarded)?;
        push_if_nonzero(body, len, guarded, loc);
        Ok(())
    }

    /// Whether the module defines `name`, which then replaces CBMC's model of it.
    fn module_defines(&self, name: &str) -> bool {
        let Ok(name) = std::ffi::CString::new(name) else {
            return false;
        };
        // SAFETY: `self.function` is a global of the live module; `name` is NUL-terminated, and
        // `LLVMGetNamedFunction` returns null or a `Function`, as `LLVMCountBasicBlocks` needs.
        unsafe {
            let module = LLVMGetGlobalParent(self.function.as_value_ref());
            let function = LLVMGetNamedFunction(module, name.as_ptr());
            !function.is_null() && LLVMCountBasicBlocks(function) != 0
        }
    }

    /// Fail closed on CBMC's `builtin` model when the module defines it: the call must run the
    /// definition, but the builtin's hardcoded C signature need not match the intrinsic's.
    fn reject_defined_builtin(&self, builtin: BuiltinFn, loc: Location) -> Result<()> {
        let name = builtin.to_string();
        if !self.module_defines(&name) {
            return Ok(());
        }
        Err(self
            .unsupported_intrinsic(
                &name,
                format!("lowering to `{name}` would bypass its definition"),
            )
            .with_location(loc)
            .into())
    }

    fn lower_builtin_call(
        &mut self,
        builtin: BuiltinFn,
        args: &[Expr],
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        self.reject_defined_builtin(builtin, loc)?;
        // CBMC may later replace builtin callees with library bodies; attach the call-site
        // location to the callee expression itself so that rewrite path never sees a nil source
        // location on the symbol expression being replaced.
        let function = builtin.as_expr().with_location(loc);
        let args = self.normalize_builtin_args(builtin, args);
        let arguments = Expr::cast_arguments_to_target_equivalent_function_parameter_types(
            &function,
            args,
            self.symbols.machine_model(),
        );
        let lhs = if instruction.get_type().is_void_type() {
            None
        } else {
            let result = self.declare_instruction_result(instruction)?;
            if result.typ() == &builtin.return_type() {
                Some(result)
            } else {
                // LLVM often spells libc-like results as plain integers (`i32`), while CBMC
                // models the builtin with its C type (`c_int`). Call through a builtin-typed
                // temp and cast once so the statement itself stays well-typed.
                let tmp = self.declare_hidden_local(
                    &format!("{}_ret", builtin),
                    builtin.return_type(),
                    self.instruction_location(instruction),
                );
                body.push(Stmt::function_call(
                    Some(tmp.clone()),
                    function.clone(),
                    arguments,
                    loc,
                ));
                body.push(Stmt::assign(
                    result.clone(),
                    tmp.cast_to(result.typ().clone()),
                    loc,
                ));
                return Ok(());
            }
        };
        body.push(Stmt::function_call(lhs, function, arguments, loc));
        Ok(())
    }

    fn lower_minmax_intrinsic(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        debug_assert_eq!(args.len(), 2);
        let lhs = args
            .first()
            .cloned()
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "missing min/max lhs"))?;
        let rhs = args
            .get(1)
            .cloned()
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "missing min/max rhs"))?;
        if lhs.typ().is_vector() || rhs.typ().is_vector() {
            return self.assign_result(
                instruction,
                body,
                self.lower_vector_minmax_value(callee_name, lhs.clone(), rhs, lhs.typ().clone())?,
            );
        }
        if !lhs.typ().is_integer() || lhs.typ() != rhs.typ() {
            return Err(self
                .unsupported_intrinsic(callee_name, "min/max expects matching integer operands")
                .into());
        }

        let is_signed = callee_name.starts_with("llvm.s");
        let is_min = callee_name.starts_with("llvm.umin") || callee_name.starts_with("llvm.smin");
        let value = self.minmax_value(is_signed, is_min, lhs, rhs)?;
        self.assign_result(instruction, body, value)
    }

    /// `__CPROVER_assume` / `llvm.assume`: assume the sole condition argument, as a bool.
    fn lower_assume(
        &self,
        callee_name: &str,
        args: &[Expr],
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        let [cond] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects one argument")
                .with_location(loc)
                .into());
        };
        if !cond.can_cast_to(&Type::bool()) {
            return Err(self
                .unsupported_intrinsic(callee_name, "non-boolean condition")
                .with_location(loc)
                .into());
        }
        body.push(Stmt::assume(cond.clone().cast_to(Type::bool()), loc));
        Ok(())
    }

    /// CBMC builtins that are not ordinary functions. CBMC's C typechecker resolves these to
    /// expressions (`do_special_functions` in `c_typecheck_expr.cpp`); our GOTO bypasses that
    /// typechecker, so an unlowered call would reach CBMC as a bodiless function returning
    /// nondet. Lower the ones the bindings express and reject the rest. Other `__CPROVER_*`
    /// functions (havoc_object, havoc_slice, array_set, the threading runtime) are implemented
    /// by CBMC itself or its library and stay ordinary calls.
    fn try_lower_cprover_builtin(
        &mut self,
        instruction: InstructionValue<'ctx>,
        callee_name: &str,
        args: &[Expr],
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<bool> {
        let Some(builtin) = callee_name.strip_prefix("__CPROVER_") else {
            return Ok(false);
        };
        let as_void_ptr = |expr: &Expr| -> Result<Expr> {
            if !expr.typ().is_pointer() {
                return Err(self
                    .unsupported_intrinsic(callee_name, "expects a pointer argument")
                    .with_location(loc)
                    .into());
            }
            Ok(expr.clone().cast_to(Type::void_pointer()))
        };
        let unary_ptr = || -> Result<Expr> {
            let [ptr] = args else {
                return Err(self
                    .unsupported_intrinsic(callee_name, "expects one argument")
                    .with_location(loc)
                    .into());
            };
            as_void_ptr(ptr)
        };
        let value = match builtin {
            "assume" => {
                self.lower_assume(callee_name, args, body, loc)?;
                return Ok(true);
            }
            "assert" => {
                let [cond, desc] = args else {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects two arguments")
                        .with_location(loc)
                        .into());
                };
                if !cond.can_cast_to(&Type::bool()) {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "non-boolean condition")
                        .with_location(loc)
                        .into());
                }
                if !desc.typ().is_pointer() {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects a pointer message argument")
                        .with_location(loc)
                        .into());
                }
                // Preserve the user's description so CBMC property reports stay meaningful; fall
                // back to the callee name when the message is not a constant string literal.
                let message = self
                    .constant_string_operand(instruction, 1)
                    .unwrap_or_else(|| callee_name.to_owned());
                body.push(Stmt::assert(
                    cond.clone().cast_to(Type::bool()),
                    "assert",
                    &message,
                    loc,
                ));
                return Ok(true);
            }
            _ if builtin.starts_with("nondet_") => {
                if !args.is_empty() {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects no arguments")
                        .with_location(loc)
                        .into());
                }
                let lhs = self.declare_instruction_result(instruction)?;
                let value = util::nondet_expr(lhs.typ().clone(), self.symbols);
                body.push(Stmt::assign(lhs, value, loc));
                return Ok(true);
            }
            "same_object" => {
                let [lhs, rhs] = args else {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects two arguments")
                        .with_location(loc)
                        .into());
                };
                as_void_ptr(lhs)?.same_object(as_void_ptr(rhs)?)
            }
            // CBMC checks `w_ok` and `rw_ok` exactly as `r_ok` (goto_check_c's `r_or_w_ok`).
            "r_ok" | "w_ok" | "rw_ok" => {
                let [ptr, size] = args else {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects two arguments")
                        .with_location(loc)
                        .into());
                };
                if !(size.typ().is_integer() || size.typ().is_c_bool() || size.typ().is_bool()) {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects an integer size argument")
                        .with_location(loc)
                        .into());
                }
                as_void_ptr(ptr)?.r_ok(size.clone().cast_to(Type::size_t()))
            }
            "isnanf" | "isnand" | "isinff" | "isinfd" | "isfinitef" | "isfinited" => {
                let [x] = args else {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "expects one argument")
                        .with_location(loc)
                        .into());
                };
                let (predicate, suffix) = builtin.split_at(builtin.len() - 1);
                let typed = if suffix == "d" {
                    x.typ().is_double()
                } else {
                    x.typ().is_float()
                };
                if !typed {
                    return Err(self
                        .unsupported_intrinsic(callee_name, "argument type does not match")
                        .with_location(loc)
                        .into());
                }
                match predicate {
                    "isnan" => x.clone().is_nan(),
                    "isinf" => x.clone().is_inf(),
                    _ => x.clone().is_finite(),
                }
            }
            "OBJECT_SIZE" => unary_ptr()?.object_size(),
            "POINTER_OBJECT" => unary_ptr()?.pointer_object(),
            "POINTER_OFFSET" => unary_ptr()?.pointer_offset(),
            "DYNAMIC_OBJECT" => unary_ptr()?.dynamic_object(),
            _ if UNLOWERED_EXPRESSION_BUILTINS.contains(&builtin) => {
                return Err(self
                    .unsupported_intrinsic(callee_name, "unsupported CBMC builtin")
                    .with_location(loc)
                    .into());
            }
            _ => return Ok(false),
        };
        self.assign_result(instruction, body, value)?;
        Ok(true)
    }

    /// `llvm.{u,s}cmp`: three-way comparison, `-1`/`0`/`1` in the result type; vector overloads
    /// compare lane by lane.
    fn lower_three_way_cmp_intrinsic(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let [lhs, rhs] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        let result_type = self.declare_instruction_result(instruction)?.typ().clone();
        let signed = callee_name.starts_with("llvm.scmp.");
        // The `c_int` constants are cast to the result type: -1 wraps to all-ones in iN.
        let cmp = |lhs: Expr, rhs: Expr| -> Result<Expr> {
            if !lhs.typ().is_integer() || lhs.typ() != rhs.typ() {
                return Err(self
                    .unsupported_intrinsic(callee_name, "expects matching integer operands")
                    .into());
            }
            let (lhs, rhs) = if signed {
                (self.signed_view(lhs)?, self.signed_view(rhs)?)
            } else {
                (lhs, rhs)
            };
            let int = |v: i64| Expr::int_constant(v, Type::c_int());
            Ok(lhs
                .clone()
                .lt(rhs.clone())
                .ternary(int(-1), lhs.gt(rhs).ternary(int(1), int(0))))
        };
        let value = match result_type.base_type() {
            Some(lane) if result_type.is_vector() => self.map_lanes(&result_type, |i| {
                Ok(cmp(
                    self.aggregate_component(lhs.clone(), i)?,
                    self.aggregate_component(rhs.clone(), i)?,
                )?
                .cast_to(lane.clone()))
            })?,
            _ => cmp(lhs.clone(), rhs.clone())?,
        };
        self.assign_result(instruction, body, value)
    }

    /// `llvm.experimental.cttz.elts`: the index of the first nonzero lane of an integer vector, or
    /// the lane count if all are zero. With the `is_zero_poison` flag, an all-false mask yields poison
    /// (nondet), as for `llvm.cttz`.
    fn lower_cttz_elts(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
    ) -> Result<Expr> {
        let [mask, _] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        let zero_is_poison = self.intrinsic_flag(callee_name, args)?;
        let len = mask
            .typ()
            .len()
            .filter(|_| {
                mask.typ().is_vector()
                    && mask
                        .typ()
                        .base_type()
                        .is_some_and(|lane| lane.is_integer() || lane.is_c_bool())
            })
            .ok_or_else(|| {
                self.unsupported_intrinsic(callee_name, "expects a fixed integer vector")
            })?;
        let result = self.types.lower_instruction_result(instruction)?;
        // A return type too narrow for the lane count is undefined behavior for every input.
        let width = if result.is_c_bool() {
            Some(1)
        } else {
            result.width()
        };
        if width.is_none_or(|width| width < 64 && len >> width != 0) {
            return Err(self
                .unsupported_intrinsic(
                    callee_name,
                    format!("return type too narrow for {len} lanes"),
                )
                .into());
        }
        let none = if zero_is_poison {
            self.poison(result.clone())
        } else {
            Expr::int_constant(len, result.clone())
        };
        (0..len as usize).rev().try_fold(none, |rest, lane| {
            let set = self
                .aggregate_component(mask.clone(), lane)?
                .cast_to(Type::bool());
            Ok(set.ternary(Expr::int_constant(lane, result.clone()), rest))
        })
    }

    /// `llvm.vector.reduce.<op>` over integer lanes: a left fold with the scalar operator. Integer
    /// `add`/`mul` wrap like their scalar LLVM counterparts, so the fold order is unobservable. The
    /// accumulator is a hidden local so `min`/`max` steps stay linear in size instead of
    /// duplicating the running value into both ternary arms.
    fn lower_vector_reduce_intrinsic(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let op = callee_name
            .strip_prefix("llvm.vector.reduce.")
            .and_then(|rest| rest.split('.').next())
            .unwrap_or_default();
        if !matches!(
            op,
            "add" | "mul" | "and" | "or" | "xor" | "smin" | "smax" | "umin" | "umax"
        ) {
            return Err(self
                .unsupported_intrinsic(callee_name, "unsupported vector reduction")
                .into());
        }
        let vector = args
            .first()
            .cloned()
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "missing reduction operand"))?;
        let lane_type = vector
            .typ()
            .base_type()
            .filter(|typ| vector.typ().is_vector() && typ.is_integer())
            .cloned()
            .ok_or_else(|| {
                self.unsupported_intrinsic(callee_name, "vector reduction expects integer lanes")
            })?;
        let len = vector.typ().len().unwrap_or(0) as usize;
        let loc = self.instruction_location(instruction);
        let acc = self.declare_hidden_local("reduce", lane_type, loc);
        body.push(Stmt::assign(
            acc.clone(),
            self.aggregate_component(vector.clone(), 0)?,
            loc,
        ));
        for lane in 1..len {
            let x = self.aggregate_component(vector.clone(), lane)?;
            let a = acc.clone();
            let value = match op {
                "add" => Self::int_arith(InstructionOpcode::Add, a, x),
                "mul" => Self::int_arith(InstructionOpcode::Mul, a, x),
                "and" => a.bitand(x),
                "or" => a.bitor(x),
                "xor" => a.bitxor(x),
                _ => self.minmax_value(op.starts_with('s'), op.ends_with("min"), a, x)?,
            };
            body.push(Stmt::assign(acc.clone(), value, loc));
        }
        self.assign_result(instruction, body, acc)
    }

    fn lower_funnel_shift_intrinsic(
        &mut self,
        is_left: bool,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        debug_assert_eq!(args.len(), 3);
        let lhs = args[0].clone();
        let rhs = args[1].clone();
        let shift = args[2].clone();

        if lhs.typ().is_vector() {
            return Err(self
                .unsupported_intrinsic(
                    callee_name,
                    "vector funnel shift intrinsics are unsupported",
                )
                .into());
        }

        let result_type = lhs.typ().clone();
        if !result_type.is_integer() {
            return Err(self
                .unsupported_intrinsic(
                    callee_name,
                    "funnel shift intrinsics expect integer operands",
                )
                .into());
        }

        let width = self.integer_width(&result_type)?;
        let width_expr = Expr::int_constant(width, result_type.clone());
        let zero = result_type.zero();
        let shift_mod = shift.cast_to(result_type.clone()).rem(width_expr.clone());
        let shift_is_zero = shift_mod.clone().eq(zero.clone());
        let unclamped_reverse_shift = width_expr.sub(shift_mod.clone());
        let reverse_shift = shift_is_zero
            .clone()
            .ternary(zero.clone(), unclamped_reverse_shift);
        debug_assert_eq!(rhs.typ(), &result_type);

        let shifted = if is_left {
            lhs.clone()
                .shl(shift_mod.clone())
                .bitor(rhs.clone().lshr(reverse_shift))
        } else {
            lhs.clone()
                .shl(reverse_shift)
                .bitor(rhs.clone().lshr(shift_mod.clone()))
        };
        let identity = if is_left { lhs } else { rhs };
        let value = shift_is_zero.ternary(identity, shifted);

        self.assign_result(instruction, body, value)
    }

    fn lower_overflow_intrinsic(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
        op: fn(Expr, Expr) -> Expr,
        signed: bool,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let result = self.declare_instruction_result(instruction)?;
        let [lhs, rhs] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        let fields = result
            .typ()
            .lookup_components(self.symbols)
            .filter(|fields| fields.len() >= 2 && fields[0].typ().len() == fields[1].typ().len())
            .ok_or_else(|| {
                self.unsupported_intrinsic(callee_name, "unsupported overflow result shape")
            })?;
        let result_type = fields[0].typ();
        let overflow_type = fields[1].typ();
        if lhs.typ() != &result_type || rhs.typ() != &result_type {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects matching integer operands")
                .into());
        }
        let scalar_type = result_type
            .base_type()
            .filter(|_| result_type.is_vector())
            .unwrap_or(&result_type);
        let op_type = self.int_type(scalar_type, signed)?;
        // CBMC exposes overflow-with-result as its own struct type. Register that type so we can
        // project `result` / `overflowed`, then rebuild the LLVM aggregate result shape explicitly.
        self.ensure_overflow_result_symbol(op_type.clone());
        let overflow =
            |lhs: Expr, rhs: Expr| op(lhs.cast_to(op_type.clone()), rhs.cast_to(op_type.clone()));
        let value = self.zip_lanes(&result_type, lhs, rhs, |lhs, rhs| {
            overflow(lhs, rhs).member("result", self.symbols)
        })?;
        let overflowed = self.zip_lanes(&overflow_type, lhs, rhs, |lhs, rhs| {
            overflow(lhs, rhs).member("overflowed", self.symbols)
        })?;
        let result_expr = Expr::struct_expr_from_values(
            result.typ().clone(),
            vec![value.clone(), overflowed.clone()],
            self.symbols,
        );

        body.push(Stmt::assign(result.clone(), result_expr, loc));
        self.aggregates
            .insert(instruction.as_value_ref() as usize, vec![value, overflowed]);
        Ok(())
    }

    fn lower_saturating_intrinsic(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let [lhs, rhs] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        if lhs.typ() != rhs.typ() {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects matching integer operands")
                .into());
        }
        let typ = lhs.typ().clone();
        let scalar_type = typ.base_type().filter(|_| typ.is_vector()).unwrap_or(&typ);
        let signed = callee_name.starts_with("llvm.s");
        let op_type = self.int_type(scalar_type, signed)?;
        let op: fn(Expr, Expr) -> Expr = if callee_name.starts_with("llvm.uadd.sat")
            || callee_name.starts_with("llvm.sadd.sat")
        {
            Expr::add_overflow_result
        } else if callee_name.starts_with("llvm.usub.sat")
            || callee_name.starts_with("llvm.ssub.sat")
        {
            Expr::sub_overflow_result
        } else {
            return Err(self
                .unsupported_intrinsic(callee_name, "unsupported saturating arithmetic intrinsic")
                .into());
        };
        // On overflow, saturate to `on_neg` if `lhs < 0` (signed only), else to `on_pos`.
        let (on_neg, on_pos) = if signed {
            (
                self.integer_signed_min_value(&op_type)?,
                self.integer_signed_max_value(&op_type)?,
            )
        } else if callee_name.starts_with("llvm.uadd.sat") {
            let max = self.integer_max_value(&op_type)?;
            (max.clone(), max)
        } else {
            (op_type.zero(), op_type.zero())
        };
        self.ensure_overflow_result_symbol(op_type.clone());
        let value = self.zip_lanes(&typ, lhs, rhs, |lhs, rhs| {
            let lhs = lhs.cast_to(op_type.clone());
            let overflow = op(lhs.clone(), rhs.cast_to(op_type.clone()));
            let sat = if signed {
                lhs.lt(op_type.zero())
                    .ternary(on_neg.clone(), on_pos.clone())
            } else {
                on_pos.clone()
            };
            overflow
                .clone()
                .member("overflowed", self.symbols)
                .cast_to(Type::bool())
                .ternary(sat, overflow.member("result", self.symbols))
        })?;
        self.assign_result(instruction, body, value)
    }

    fn lower_mulh_intrinsic(
        &mut self,
        callee_name: &str,
        instruction: InstructionValue<'ctx>,
        args: &[Expr],
        body: &mut Vec<Stmt>,
        signed: bool,
    ) -> Result<()> {
        let [lhs, rhs] = args else {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects two operands")
                .into());
        };
        if lhs.typ() != rhs.typ() {
            return Err(self
                .unsupported_intrinsic(callee_name, "expects matching integer operands")
                .into());
        }
        let typ = lhs.typ().clone();
        let scalar_type = typ.base_type().filter(|_| typ.is_vector()).unwrap_or(&typ);
        let op_type = self.int_type(scalar_type, signed)?;
        let width = self.integer_width(&op_type)?;
        let wide_width = width
            .checked_mul(2)
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "operand bit width overflow"))?;
        let wide_type = if signed {
            Type::signed_int(wide_width)
        } else {
            Type::unsigned_int(wide_width)
        };
        // Keep the shift count unsigned: for `i1` (`wide_width == 2`), `2` does not fit in
        // `signedbv[2]`, which makes CBMC's undefined-shift check wrap the bound to `-2`.
        let shift = Expr::int_constant(width, Type::unsigned_int(wide_width));
        let value = self.zip_lanes(&typ, lhs, rhs, |lhs, rhs| {
            let lhs = lhs.cast_to(op_type.clone()).cast_to(wide_type.clone());
            let rhs = rhs.cast_to(op_type.clone()).cast_to(wide_type.clone());
            let product = lhs.mul(rhs);
            let shifted = if signed {
                product.ashr(shift.clone())
            } else {
                product.lshr(shift.clone())
            };
            shifted.cast_to(op_type.clone())
        })?;
        self.assign_result(instruction, body, value)
    }

    fn integer_max_value(&self, typ: &Type) -> Result<Expr> {
        let width = self.integer_width(typ)?;
        Ok(Expr::int_constant(
            (BigInt::from(1u8) << width) - 1u8,
            typ.clone(),
        ))
    }

    fn integer_signed_max_value(&self, typ: &Type) -> Result<Expr> {
        let width = self.integer_width(typ)?;
        Ok(Expr::int_constant(
            (BigInt::from(1u8) << (width - 1)) - 1u8,
            typ.clone(),
        ))
    }

    fn integer_signed_min_value(&self, typ: &Type) -> Result<Expr> {
        let width = self.integer_width(typ)?;
        // Pass the unsigned two's-complement bit pattern (`1 << (width - 1)`) rather than a
        // negative `BigInt`: `cprover_bindings`'s `two_complement` panics on `width == 1`
        // because `|-1| < max_int(1, false)` is false.
        Ok(Expr::int_constant(
            BigInt::from(1u8) << (width - 1),
            typ.clone(),
        ))
    }

    fn integer_width(&self, typ: &Type) -> Result<u64> {
        if typ.is_c_bool() || typ.is_bool() {
            return Ok(1);
        }
        typ.native_width(self.symbols.machine_model())
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::Intrinsic,
                    format!(
                        "expected fixed-width integer type for intrinsic in {}",
                        self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
                .into()
            })
    }

    fn ensure_overflow_result_symbol(&mut self, operand_type: Type) {
        let overflow_type = arithmetic_overflow_result_type(operand_type);
        let tag = overflow_type.tag().unwrap();
        let symbol_name = format!("tag-{tag}");
        if self.symbols.lookup(symbol_name).is_none() {
            self.symbols
                .insert(Symbol::aggr_ty(overflow_type, tag.to_string()));
        }
    }

    fn normalize_builtin_args(&self, builtin: BuiltinFn, args: &[Expr]) -> Vec<Expr> {
        let mut args = args.to_vec();
        if matches!(builtin, BuiltinFn::Memset)
            && let Some(value) = args.get_mut(1)
        {
            // CBMC models `memset` with the C ABI shape `(void *, int, size_t)`, not LLVM's
            // narrower byte-typed fill argument.
            *value = value.clone().cast_to(Type::c_int());
        }
        if matches!(builtin, BuiltinFn::Powi | BuiltinFn::Powif)
            && let Some(exponent) = args.get_mut(1)
            && let Some(signed) = exponent.typ().to_signed()
        {
            // The `powi` exponent is a signed integer of any width; our integers are unsigned.
            *exponent = exponent.clone().cast_to(signed).cast_to(Type::c_int());
        }
        args
    }

    fn lower_atomic_rmw(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let result = self.declare_instruction_result(instruction)?;
        self.types
            .check_memory_layout(instruction.get_type(), MemoryUse::Access)?;
        let ptr = self.lower_operand(instruction, 0)?;
        let value = self.lower_operand(instruction, 1)?;
        let elem_type = result.typ().clone();
        let deref = ptr.cast_to(elem_type.clone().to_pointer()).dereference();

        let rhs = match instruction.get_atomic_rmw_bin_op().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("malformed atomicrmw in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })? {
            AtomicRMWBinOp::Xchg => value.cast_to(elem_type.clone()),
            AtomicRMWBinOp::Add => result.clone().plus(value.cast_to(elem_type.clone())),
            AtomicRMWBinOp::Sub => result.clone().sub(value.cast_to(elem_type.clone())),
            AtomicRMWBinOp::And => result.clone().bitand(value.cast_to(elem_type.clone())),
            AtomicRMWBinOp::Or => result.clone().bitor(value.cast_to(elem_type.clone())),
            AtomicRMWBinOp::Xor => result.clone().bitxor(value.cast_to(elem_type.clone())),
            op => {
                return Err(Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!(
                        "unsupported atomicrmw op {:?} in {}",
                        op, self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
                .into());
            }
        };

        body.push(Stmt::atomic_block(
            vec![
                Stmt::assign(result.clone(), deref.clone(), loc),
                Stmt::assign(deref, rhs, loc),
            ],
            loc,
        ));
        Ok(())
    }

    fn lower_atomic_cmpxchg(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let result = self.declare_instruction_result(instruction)?;
        let fields = result
            .typ()
            .lookup_components(self.symbols)
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!(
                        "cmpxchg result is not a lowered aggregate in {}",
                        self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
            })?;
        if fields.len() < 2 {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "cmpxchg result shape is unsupported in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }

        let value_type = fields[0].typ().clone();
        let success_type = fields[1].typ().clone();
        let old = self.declare_hidden_local(
            "cmpxchg_old",
            value_type.clone(),
            self.instruction_location(instruction),
        );
        let success = self.declare_hidden_local(
            "cmpxchg_success",
            Type::bool(),
            self.instruction_location(instruction),
        );

        let ptr = self.lower_operand(instruction, 0)?;
        // SAFETY: `instruction` is a cmpxchg, which the verifier guarantees has 3 operands.
        let compared = unsafe { LLVMTypeOf(LLVMGetOperand(instruction.as_value_ref(), 1)) };
        self.types
            // SAFETY: `compared` is a live type (int or ptr, as the verifier requires of cmpxchg).
            .check_memory_layout(unsafe { AnyTypeEnum::new(compared) }, MemoryUse::Access)?;
        let cmp = self
            .lower_operand(instruction, 1)?
            .cast_to(value_type.clone());
        let new_value = self
            .lower_operand(instruction, 2)?
            .cast_to(value_type.clone());
        let deref = ptr.cast_to(value_type.clone().to_pointer()).dereference();
        let result_expr = Expr::struct_expr_from_values(
            result.typ().clone(),
            vec![old.clone(), success.clone().cast_to(success_type)],
            self.symbols,
        );

        body.push(Stmt::atomic_block(
            vec![
                Stmt::assign(old.clone(), deref.clone(), loc),
                Stmt::assign(success.clone(), old.clone().eq(cmp), loc),
                Stmt::if_then_else(
                    success.clone(),
                    Stmt::assign(deref, new_value, loc),
                    None,
                    loc,
                ),
                Stmt::assign(result.clone(), result_expr, loc),
            ],
            loc,
        ));
        // `extractvalue` on the immediate `cmpxchg` result is common; cache the lowered
        // field expressions so we can answer it without adding general aggregate SSA support.
        self.aggregates.insert(
            instruction.as_value_ref() as usize,
            vec![old, success.cast_to(Type::c_bool())],
        );
        Ok(())
    }

    fn lower_extractvalue(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let aggregate = self.operand_value(
            instruction,
            0,
            UnsupportedFeature::Instruction,
            "malformed extractvalue aggregate",
        )?;
        let indices = instruction.get_indices();
        if let Some(fields) = self.aggregates.get(&(aggregate.as_value_ref() as usize))
            && indices.len() == 1
        {
            let value = fields.get(indices[0] as usize).cloned().ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!(
                        "extractvalue index {} out of range in {}",
                        indices[0], self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
            })?;
            let result = self.declare_instruction_result(instruction)?;
            body.push(Stmt::assign(
                result.clone(),
                value.cast_to(result.typ().clone()),
                loc,
            ));
            return Ok(());
        }

        let aggregate = self.lower_value(aggregate)?;
        let value = self.project_aggregate_value(aggregate, &indices)?;
        let result = self.declare_instruction_result(instruction)?;
        body.push(Stmt::assign(
            result.clone(),
            value.cast_to(result.typ().clone()),
            loc,
        ));
        Ok(())
    }

    fn lower_insertvalue(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let indices = instruction.get_indices();
        if indices.is_empty() {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("insertvalue without indices in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }

        let aggregate = self.lower_operand(instruction, 0)?;
        let value = self.lower_operand(instruction, 1)?;
        let rebuilt = self.insert_aggregate_value(aggregate, &indices, value)?;
        let result = self.declare_instruction_result(instruction)?;
        body.push(Stmt::assign(
            result.clone(),
            rebuilt.cast_to(result.typ().clone()),
            loc,
        ));
        Ok(())
    }

    fn lower_insertelement(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let vector = self.lower_operand(instruction, 0)?;
        let value = self.lower_operand(instruction, 1)?;
        let index = self.lower_operand(instruction, 2)?;
        let elem_type = vector.typ().base_type().cloned().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("insertelement expects a vector in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;

        // GOTO has vector values but no persistent single-lane update primitive, so model
        // insertelement by rebuilding the whole vector with a lane-wise select.
        let result = self.declare_instruction_result(instruction)?;
        let value = self.map_lanes(result.typ(), |lane| {
            let current = self.aggregate_component(vector.clone(), lane)?;
            Ok(index
                .clone()
                .eq(Expr::int_constant(lane, index.typ().clone()))
                .ternary(value.clone().cast_to(elem_type.clone()), current))
        })?;
        body.push(Stmt::assign(result, value, loc));
        Ok(())
    }

    fn lower_extractelement(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let vector = self.lower_operand(instruction, 0)?;
        let index = self.lower_operand(instruction, 1)?;
        let value = self.array_like_component(vector, index)?;
        let result = self.declare_instruction_result(instruction)?;
        body.push(Stmt::assign(
            result.clone(),
            value.cast_to(result.typ().clone()),
            loc,
        ));
        Ok(())
    }

    fn lower_shufflevector(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
    ) -> Result<()> {
        let loc = self.instruction_location(instruction);
        let vector1 = self.lower_operand(instruction, 0)?;
        let vector2 = self.lower_operand(instruction, 1)?;
        let result = self.declare_instruction_result(instruction)?;
        let vector1_len = vector1.typ().len().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "shufflevector expects vector operands in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let elem_type = result.typ().base_type().cloned().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "shufflevector expects a vector result in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
        })?;

        // Undef mask lanes are unconstrained in LLVM IR; emit nondet for those lanes rather
        // than silently pinning them to one arbitrary source element.
        let value = self.map_lanes(result.typ(), |lane| {
            // SAFETY: `instruction` is a shufflevector, and `lane` < the result width, which is
            // its mask length.
            let mask = unsafe { LLVMGetMaskValue(instruction.as_value_ref(), lane as u32) };
            if mask < 0 {
                return Ok(util::nondet_expr(elem_type.clone(), self.symbols));
            }
            let index = mask as u64;
            if index < vector1_len {
                self.aggregate_component(vector1.clone(), index as usize)
            } else {
                self.aggregate_component(vector2.clone(), (index - vector1_len) as usize)
            }
        })?;
        body.push(Stmt::assign(result, value, loc));
        Ok(())
    }

    /// Build a value of vector type `typ` (or the array that `<N x ptr>` lowers to) whose lane
    /// `i` is `lane(i)`.
    fn map_lanes(&self, typ: &Type, lane: impl FnMut(usize) -> Result<Expr>) -> Result<Expr> {
        let len = typ.len().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("expected a fixed vector in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let elems = (0..len as usize).map(lane).collect::<Result<Vec<_>>>()?;
        self.rebuild_aggregate(typ.clone(), elems)
    }

    /// Apply the scalar binary `op` to `lhs` and `rhs`, lane by lane when `typ` is a vector, and
    /// cast each result to `typ` (or its lane type).
    fn zip_lanes(
        &self,
        typ: &Type,
        lhs: &Expr,
        rhs: &Expr,
        op: impl Fn(Expr, Expr) -> Expr,
    ) -> Result<Expr> {
        match typ.base_type() {
            Some(lane) if typ.is_vector() => self.map_lanes(typ, |i| {
                let lhs = self.aggregate_component(lhs.clone(), i)?;
                let rhs = self.aggregate_component(rhs.clone(), i)?;
                Ok(op(lhs, rhs).cast_to(lane.clone()))
            }),
            _ => Ok(op(lhs.clone(), rhs.clone()).cast_to(typ.clone())),
        }
    }

    fn project_aggregate_value(&self, aggregate: Expr, indices: &[u32]) -> Result<Expr> {
        if indices.is_empty() {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("extractvalue without indices in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }

        let mut current = aggregate;
        for &index in indices {
            current = self.aggregate_component(current, index as usize)?;
        }
        Ok(current)
    }

    fn insert_aggregate_value(
        &self,
        aggregate: Expr,
        indices: &[u32],
        value: Expr,
    ) -> Result<Expr> {
        let (&index, rest) = indices.split_first().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("insertvalue without indices in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let mut components = self.aggregate_components(aggregate.clone())?;
        let slot = components.get_mut(index as usize).ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "aggregate index {} out of range in {}",
                    index, self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
        })?;

        *slot = if rest.is_empty() {
            value.cast_to(slot.typ().clone())
        } else {
            self.insert_aggregate_value(slot.clone(), rest, value)?
        };
        self.rebuild_aggregate(aggregate.typ().clone(), components)
    }

    fn aggregate_component(&self, aggregate: Expr, index: usize) -> Result<Expr> {
        let typ = aggregate.typ().clone();
        if typ.is_struct_tag() {
            let field = format!("field{index}");
            if typ.lookup_field(field.as_str(), self.symbols).is_none() {
                return Err(Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!(
                        "aggregate index {} out of range in {}",
                        index, self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
                .into());
            }
            return Ok(aggregate.member(field, self.symbols));
        }

        self.array_like_component(aggregate, Expr::int_constant(index as u64, Type::ssize_t()))
    }

    fn array_like_component(&self, aggregate: Expr, index: Expr) -> Result<Expr> {
        let typ = aggregate.typ().clone();
        let elem_type = typ.base_type().cloned().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("unsupported aggregate access in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let len = typ.len().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("unsupported aggregate access in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        // Only constant indices are range-checked here. Symbolic indices stay symbolic and are
        // delegated to CBMC, which keeps this helper small and avoids duplicating index semantics.
        if let Some(constant) = index.int_constant_value()
            && usize::try_from(constant.clone())
                .ok()
                .is_none_or(|index| index >= len as usize)
        {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "aggregate index {} out of range in {}",
                    constant, self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }

        Ok(aggregate
            .index(index.cast_to(Type::ssize_t()))
            .cast_to(elem_type))
    }

    fn aggregate_components(&self, aggregate: Expr) -> Result<Vec<Expr>> {
        let typ = aggregate.typ().clone();
        if typ.is_struct_tag() {
            let fields = typ.lookup_components(self.symbols).ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!("missing aggregate definition in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
            })?;
            return Ok(fields
                .iter()
                .filter(|field| !field.is_padding())
                .map(|field| aggregate.clone().member(field.name(), self.symbols))
                .collect());
        }

        let len = typ.len().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("unsupported aggregate update in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        Ok((0..len)
            .map(|index| {
                aggregate
                    .clone()
                    .index(Expr::int_constant(index, Type::ssize_t()))
            })
            .collect())
    }

    fn rebuild_aggregate(&self, typ: Type, components: Vec<Expr>) -> Result<Expr> {
        // LLVM aggregate updates are persistent values, not in-place mutation. Rebuild only the
        // traversed aggregate layer so nested `insertvalue` keeps SSA semantics without extra state.
        if typ.is_struct_tag() {
            return Ok(Expr::struct_expr_from_values(typ, components, self.symbols));
        }
        if typ.is_array() {
            return Ok(Expr::array_expr(typ, components));
        }
        if typ.is_vector() {
            return Ok(Expr::vector_expr(typ, components));
        }
        Err(Diagnostic::unsupported_feature(
            UnsupportedFeature::Instruction,
            format!("unsupported aggregate update in {}", self.function_name),
        )
        .with_symbol(self.function_name.clone())
        .into())
    }

    fn validate_landingpad_shape(&mut self, instruction: InstructionValue<'ctx>) -> Result<()> {
        let loc = self.instruction_location(instruction);
        // SAFETY: `instruction` is a landingpad, as `LLVMGetNumClauses` requires.
        let clause_count = unsafe { LLVMGetNumClauses(instruction.as_value_ref()) };
        // SAFETY: `instruction` is a landingpad, as `LLVMIsCleanup` requires.
        let cleanup = unsafe { LLVMIsCleanup(instruction.as_value_ref()) != 0 };
        if clause_count == 0 && cleanup {
            return Ok(());
        }
        if clause_count == 1 {
            // SAFETY: the landingpad has one clause, a catch (ptr) or filter (array) constant.
            let clause =
                unsafe { BasicValueEnum::new(LLVMGetClause(instruction.as_value_ref(), 0)) };
            if clause.is_pointer_value() && clause.into_pointer_value().is_null() {
                return Ok(());
            }
        }
        Err(Diagnostic::unsupported_feature(
            UnsupportedFeature::ControlFlow,
            format!("unsupported landingpad shape in {}", self.function_name),
        )
        .with_symbol(self.function_name.clone())
        .with_location(loc)
        .into())
    }

    fn eh_active_expr(&self, location: Location) -> Result<Expr> {
        self.runtime_symbol_expr(EH_ACTIVE_SYMBOL, location)
    }

    fn eh_ptr_expr(&self, location: Location) -> Result<Expr> {
        self.runtime_symbol_expr(EH_PTR_SYMBOL, location)
    }

    fn eh_selector_expr(&self, location: Location) -> Result<Expr> {
        self.runtime_symbol_expr(EH_SELECTOR_SYMBOL, location)
    }

    fn runtime_symbol_expr(&self, name: &str, location: Location) -> Result<Expr> {
        let symbol = self.symbols.lookup(name).ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("missing runtime symbol {name}"),
            )
            .with_symbol(name.to_owned())
            .with_location(location)
        })?;
        Ok(symbol.to_expr().with_location(location))
    }

    fn clear_exception(&self, body: &mut Vec<Stmt>, loc: Location) -> Result<()> {
        body.push(Stmt::assign(
            self.eh_active_expr(loc)?,
            Expr::bool_false(),
            loc,
        ));
        body.push(Stmt::assign(
            self.eh_ptr_expr(loc)?,
            Type::void_pointer().null(),
            loc,
        ));
        body.push(Stmt::assign(
            self.eh_selector_expr(loc)?,
            Expr::int_constant(0, Type::c_int()),
            loc,
        ));
        Ok(())
    }

    fn raise_exception(
        &self,
        exn: Expr,
        selector: Expr,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        body.push(Stmt::assign(
            self.eh_active_expr(loc)?,
            Expr::bool_true(),
            loc,
        ));
        body.push(Stmt::assign(
            self.eh_ptr_expr(loc)?,
            exn.cast_to(Type::void_pointer()),
            loc,
        ));
        body.push(Stmt::assign(
            self.eh_selector_expr(loc)?,
            selector.cast_to(Type::c_int()),
            loc,
        ));
        Ok(())
    }

    /// After a call that may unwind, an exception it raised keeps unwinding: the caller returns,
    /// or, if the call site or the caller is `nounwind` (where LLVM makes unwinding undefined),
    /// fails. A `nounwind` callee fails inside itself instead.
    fn propagate_exception(
        &mut self,
        instruction: InstructionValue<'ctx>,
        call: CallSiteValue<'ctx>,
        body: &mut Vec<Stmt>,
        loc: Location,
    ) -> Result<()> {
        let nounwind = Attribute::get_named_enum_kind_id("nounwind");
        let site_nounwind = call
            .get_enum_attribute(AttributeLoc::Function, nounwind)
            .is_some();
        if super::direct_callee(instruction).is_some_and(is_nounwind)
            || (!self.may_raise && (site_nounwind || is_nounwind(self.function)))
        {
            return Ok(());
        }
        let unwind = if site_nounwind {
            let message = format!(
                "exception unwinds through a nounwind call in {}",
                self.function_name
            );
            unwind_undefined(&message, loc)
        } else {
            self.unwind_out_of_function(loc)?
        };
        let active = self.eh_active_expr(loc)?.cast_to(Type::bool());
        body.push(Stmt::if_then_else(active, unwind, None, loc));
        Ok(())
    }

    /// Leave the function with the exception in flight; unwinding out of a `nounwind` function
    /// is undefined behavior, so that fails a property instead.
    fn unwind_out_of_function(&mut self, loc: Location) -> Result<Stmt> {
        if !is_nounwind(self.function) {
            return self.exceptional_return(loc);
        }
        let message = format!("exception unwinds out of nounwind {}", self.function_name);
        Ok(unwind_undefined(&message, loc))
    }

    fn exceptional_return(&mut self, loc: Location) -> Result<Stmt> {
        let return_type = self.lowered_return_type();
        Ok(if return_type == Type::empty() {
            Stmt::ret(None, loc)
        } else {
            Stmt::ret(Some(util::nondet_expr(return_type, self.symbols)), loc)
        })
    }

    fn lower_value(&mut self, value: BasicValueEnum<'ctx>) -> Result<Expr> {
        if let Some(expr) = self.values.get(&(value.as_value_ref() as usize)) {
            return Ok(expr.clone());
        }

        let typ = self.types.lower_value(value)?;
        self.insert_pending_aggregate_symbols();

        // undef in a function body means "any value" — unlike global undef which
        // follows C static-storage zero-init (handled in GlobalLowerer).
        // SAFETY: `LLVMIsUndef` accepts any value.
        if unsafe { LLVMIsUndef(value.as_value_ref()) } != 0 {
            return Ok(self.poison(typ));
        }
        self.globals
            .lower_initializer(
                &self.function_name,
                value,
                &typ,
                self.types,
                self.symbols,
                &self.current_location(),
            )
            .map_err(|err| {
                let rendered = value.print_to_string().to_string();
                anyhow::anyhow!("{err} [while lowering value: {rendered}]")
            })
    }

    fn phi_edge_assignments(
        &mut self,
        predecessor: BasicBlock<'ctx>,
        successor: BasicBlock<'ctx>,
    ) -> Result<Vec<Stmt>> {
        let mut rhs_temps = Vec::new();
        let mut assigns = Vec::new();

        for instruction in successor.get_instructions() {
            if instruction.get_opcode() != InstructionOpcode::Phi {
                break;
            }

            let phi = PhiValue::try_from(instruction).map_err(|_| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::ControlFlow,
                    format!("invalid PHI wrapper in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
            })?;
            let (incoming, _) = phi
                .get_incomings()
                .find(|(_, block)| *block == predecessor)
                .ok_or_else(|| {
                    Diagnostic::unsupported_feature(
                        UnsupportedFeature::ControlFlow,
                        format!(
                            "missing PHI incoming edge from predecessor in {}",
                            self.function_name
                        ),
                    )
                    .with_symbol(self.function_name.clone())
                })?;
            let rhs = self.lower_value(incoming)?;
            let result = self.declare_instruction_result(phi.as_instruction())?;

            // LLVM PHI assignments happen simultaneously on an edge. Materialize each RHS
            // into a temp first so cyclic or cross-referencing PHIs keep edge semantics.
            let tmp = self.declare_hidden_local(
                "phi_edge",
                rhs.typ().clone(),
                self.instruction_location(phi.as_instruction()),
            );
            let loc = self.instruction_location(phi.as_instruction());
            rhs_temps.push(Stmt::assign(tmp.clone(), rhs, loc));
            assigns.push(Stmt::assign(
                result.clone(),
                tmp.cast_to(result.typ().clone()),
                loc,
            ));
        }

        rhs_temps.extend(assigns);
        Ok(rhs_temps)
    }

    fn compute_gep_address(
        &mut self,
        instruction: InstructionValue<'ctx>,
        base: Expr,
        mut current_type: Type,
    ) -> Result<Expr> {
        let mut ptr = base.clone().cast_to(current_type.clone().to_pointer());
        let indices = (1..instruction.get_num_operands())
            .map(|i| self.lower_operand(instruction, i))
            .collect::<Result<Vec<_>>>()?;
        let mm = self.symbols.machine_model();
        let index_width = Type::ssize_t().native_width(mm);
        // A narrower index is sign-extended to the index width (a wider one truncated).
        let offset = |index: Expr| -> Result<Expr> {
            let index = if index.typ().native_width(mm) < index_width {
                self.signed_view(index)?
            } else {
                index
            };
            Ok(index.cast_to(Type::ssize_t()))
        };

        for (position, index) in indices.into_iter().enumerate() {
            if position == 0 {
                if let Some((array, base_index)) = self.decayed_array_base(&base, &current_type) {
                    let index = offset(index)?;
                    let total_index = if base_index
                        .int_constant_value()
                        .is_some_and(|value| value == 0.into())
                    {
                        index
                    } else {
                        base_index.plus(index)
                    };
                    ptr = array.index(total_index).address_of();
                    continue;
                }
                ptr = ptr.index(offset(index)?).address_of();
                continue;
            }

            if current_type.is_struct_tag() {
                let field = self.const_field_index(&index, &current_type)?;
                let field_name = format!("field{field}");
                current_type = current_type
                    .lookup_field_type(field_name.as_str(), self.symbols)
                    .ok_or_else(|| {
                        Diagnostic::unsupported_feature(
                            UnsupportedFeature::Instruction,
                            format!("unknown GEP field {field} in {}", self.function_name),
                        )
                        .with_symbol(self.function_name.clone())
                    })?;
                ptr = ptr
                    .dereference()
                    .member(field_name, self.symbols)
                    .address_of();
                continue;
            }

            let elem_type = current_type.base_type().cloned().ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::Instruction,
                    format!(
                        "unsupported GEP through non-aggregate in {}",
                        self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
            })?;
            // After the initial pointer-step, later GEP indices descend into the pointee
            // structure, so we dereference before indexing into arrays or vectors.
            ptr = ptr.dereference().index(offset(index)?).address_of();
            current_type = elem_type;
        }

        Ok(ptr)
    }

    /// Recognize pointers that came from counted/VLA `alloca` array decay (`&slot[0]`) so the
    /// first GEP index can be folded into `&slot[i]`.
    ///
    /// Only fold when `array` is the root `Symbol` itself: if `array` is a dereferenced pointer or
    /// aggregate subobject (such as a row of a 2D array), a subsequent 1-index GEP with a negative
    /// offset may legally step into the preceding subobject in the enclosing allocation, which
    /// GOTO `Index` on the sub-array value would reject as out of bounds.
    ///
    /// The current lowering only inserts at most one pointer typecast around such addresses, so a
    /// single `Typecast(AddressOf(...))` peel is sufficient here.
    fn decayed_array_base(&self, base: &Expr, pointee: &Type) -> Option<(Expr, Expr)> {
        let peeled = match base.value() {
            ExprValue::AddressOf(inner) => inner.clone(),
            ExprValue::Typecast(inner) => match inner.value() {
                ExprValue::AddressOf(inner) => inner.clone(),
                _ => return None,
            },
            _ => return None,
        };
        let ExprValue::Index { array, index } = peeled.value() else {
            return None;
        };
        (array.is_symbol()
            && array.typ().is_array_like()
            && array.typ().base_type() == Some(pointee))
        .then(|| (array.clone(), index.clone()))
    }

    /// Returns true when the expression is already a plain address and does not need a temporary
    /// local to preserve SSA semantics.
    fn is_direct_address_expr(&self, expr: &Expr) -> bool {
        match expr.value() {
            ExprValue::AddressOf(_) => true,
            ExprValue::Typecast(inner) => matches!(inner.value(), ExprValue::AddressOf(_)),
            _ => false,
        }
    }

    fn function_expr(&self, name: &str, location: Location) -> Result<Expr> {
        let symbol = self.symbols.lookup(name).ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("missing callee symbol {name}"),
            )
            .with_symbol(name.to_owned())
        })?;
        Ok(symbol.to_expr().with_location(location))
    }

    fn declare_instruction_result(&mut self, instruction: InstructionValue<'ctx>) -> Result<Expr> {
        let key = instruction.as_value_ref() as usize;
        if let Some(expr) = self.values.get(&key) {
            return Ok(expr.clone());
        }

        let typ = self.types.lower_instruction_result(instruction)?;
        self.insert_pending_aggregate_symbols();
        let base = self.value_base_name(
            self.next_tmp,
            "tmp",
            &instruction
                .get_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        self.next_tmp += 1;
        let location = self.instruction_location(instruction);
        let (expr, _) = self.insert_local_symbol(&base, typ, false, true, location);
        // LLVM SSA values can cross basic-block boundaries, so their storage must
        // outlive the block-local scopes we use to attach labels.
        self.prologue.push(Stmt::decl(expr.clone(), None, location));
        self.values.insert(key, expr.clone());
        Ok(expr)
    }

    /// A fresh unconstrained value for `poison`, e.g. in `wraps ? poison : value`.
    ///
    /// It is a local declared right before the instruction (see [`Self::declare_poison`]), so
    /// every execution sees a new value, rather than a `nondet` side effect: CBMC's goto-convert
    /// splits a `?:` with a side effect in a branch into control flow, which symex then has to
    /// fork and merge for every such operation.
    fn poison(&self, typ: Type) -> Expr {
        let index = self.poison_count.replace(self.poison_count.get() + 1);
        // Sanitized LLVM names never contain `::`, so this cannot collide with them.
        let name = format!("{}::$poison::poison{index}", self.function_name);
        if typ.is_c_bool() {
            // An uninitialized `c_bool` holds any byte; an `i1` is only ever 0 or 1.
            self.poison.borrow_mut().push((name.clone(), Type::bool()));
            return Expr::symbol_expression(name, Type::bool()).cast_to(typ);
        }
        self.poison.borrow_mut().push((name.clone(), typ.clone()));
        Expr::symbol_expression(name, typ)
    }

    /// `value`, or `poison` where `cond` holds.
    fn poison_if(&self, cond: Option<Expr>, value: Expr) -> Expr {
        match cond {
            Some(cond) => cond.ternary(self.poison(value.typ().clone()), value),
            None => value,
        }
    }

    /// `cond`, where a violated poison-generating flag makes a result `poison` (see
    /// [`Self::poison_if`]), or `None` where the flag is not modeled as `poison`: under
    /// `--unsound=poison-flags`, which drops it, and under `--strict=poison-flags` for flags with
    /// a `message` (all but `nsw`/`nuw` on `add`/`sub`/`mul`/`shl`), which asserts that `cond`
    /// does not hold instead (see [`StrictFeature::PoisonFlags`]).
    fn poison_flag(&self, cond: Option<Expr>, message: Option<&'static str>) -> Option<Expr> {
        let cond = cond?;
        if self.unsound.contains(UnsoundFeature::PoisonFlags) {
            self.dropped_poison_flags.set(true);
            return None;
        }
        match message {
            Some(message) if self.strict.contains(&StrictFeature::PoisonFlags) => {
                self.poison_flags.borrow_mut().push((cond.not(), message));
                None
            }
            _ => Some(cond),
        }
    }

    /// Declare the locals [`Self::poison`] handed out at `body[start]`, where the lowering of the
    /// instruction that uses them begins, and append the [`Self::poison_flag`] assertions, which
    /// read only its operands.
    fn declare_poison(&mut self, body: &mut Vec<Stmt>, start: usize, location: Location) {
        let decls = std::mem::take(self.poison.get_mut())
            .into_iter()
            .map(|(name, typ)| {
                let base = name.rsplit("::").next().unwrap_or_default().to_owned();
                let symbol = Symbol::variable(name, base, typ, location)
                    .with_is_hidden(true)
                    .with_is_state_var(false)
                    .with_is_static_lifetime(false);
                let expr = symbol.to_expr().with_location(location);
                self.symbols.insert(symbol);
                Stmt::decl(expr, None, location)
            });
        let decls: Vec<Stmt> = decls.collect();
        body.splice(start..start, decls);
        let asserts = std::mem::take(self.poison_flags.get_mut());
        body.extend(
            asserts
                .into_iter()
                .map(|(cond, message)| Stmt::assert(cond, "poison", message, location)),
        );
    }

    fn declare_hidden_local(&mut self, stem: &str, typ: Type, location: Location) -> Expr {
        let (expr, _) = self.hidden_local_symbol(stem, typ, location);
        self.prologue.push(Stmt::decl(expr.clone(), None, location));
        expr
    }

    fn hidden_local_symbol(
        &mut self,
        stem: &str,
        typ: Type,
        location: Location,
    ) -> (Expr, InternedString) {
        let base = format!("{stem}{}", self.next_tmp);
        self.next_tmp += 1;
        self.insert_local_symbol(&base, typ, false, true, location)
    }

    fn make_local_identifier(&self, base_name: &str) -> InternedString {
        format!("{}::{}", self.function_name, base_name).into()
    }

    /// Insert a local named `base_name`, or a [`util::unique_name`] variant if that is taken.
    fn insert_local_symbol(
        &mut self,
        base_name: &str,
        typ: Type,
        is_parameter: bool,
        hidden: bool,
        location: Location,
    ) -> (Expr, InternedString) {
        let base_name = util::unique_name(base_name, |base| {
            self.symbols.contains(self.make_local_identifier(base))
        });
        let name = self.make_local_identifier(&base_name);
        let symbol = Symbol::variable(name, base_name, typ.clone(), location)
            .with_is_parameter(is_parameter)
            .with_is_hidden(hidden)
            .with_is_state_var(false)
            .with_is_static_lifetime(false);
        self.symbols.insert(symbol);
        if is_parameter {
            self.symbols
                .insert_parameter(self.function_name.clone(), name);
        }
        (
            Expr::symbol_expression(name, typ).with_location(location),
            name,
        )
    }

    fn value_base_name(&self, index: usize, fallback: &str, llvm_name: &str) -> String {
        let candidate = if llvm_name.is_empty() {
            format!("{fallback}{index}")
        } else {
            llvm_name.to_owned()
        };
        util::sanitize_name(&candidate)
    }

    fn operand_value(
        &self,
        instruction: InstructionValue<'ctx>,
        index: u32,
        feature: UnsupportedFeature,
        message: &str,
    ) -> Result<BasicValueEnum<'ctx>> {
        // Inkwell panics converting a `metadata` or `token` operand to a value; only intrinsics
        // take one, and those that are supported never lower it.
        if index < instruction.get_num_operands() {
            // SAFETY: `index` < the operand count, so `LLVMGetOperand` returns a live operand.
            let raw = unsafe { LLVMGetOperand(instruction.as_value_ref(), index) };
            if matches!(
                // SAFETY: `raw` is a live value; `LLVMTypeOf` and `LLVMGetTypeKind` accept any.
                unsafe { LLVMGetTypeKind(LLVMTypeOf(raw)) },
                LLVMTypeKind::LLVMMetadataTypeKind | LLVMTypeKind::LLVMTokenTypeKind
            ) {
                return Err(Diagnostic::unsupported_feature(
                    feature,
                    format!(
                        "unsupported metadata or token operand in {}",
                        self.function_name
                    ),
                )
                .with_symbol(self.function_name.clone())
                .with_location(self.instruction_location(instruction))
                .into());
            }
        }
        instruction
            .get_operand(index)
            .and_then(|operand| operand.value())
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    feature,
                    format!("{message} in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
                .with_location(self.instruction_location(instruction))
                .into()
            })
    }

    /// Resolve an operand that points at a constant NUL-terminated string global, such as the
    /// message of `__CPROVER_assert`. Returns `None` for non-literal (runtime) pointers.
    fn constant_string_operand(
        &self,
        instruction: InstructionValue<'ctx>,
        index: u32,
    ) -> Option<String> {
        let mut raw = instruction.get_operand(index)?.value()?.as_value_ref();
        // Clang spells string arguments as `@.str`, `getelementptr (@.str, 0, 0)`, or through a
        // `GlobalAlias`; peel constant expressions and alias wrappers down to the global.
        loop {
            raw = super::unwrap_global_alias(raw);
            // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
            if unsafe { LLVMIsAConstantExpr(raw).is_null() } {
                break;
            }
            // SAFETY: `raw` is a `ConstantExpr`, and every constant-expression kind has operand 0.
            raw = unsafe { LLVMGetOperand(raw, 0) };
        }
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if unsafe { LLVMIsAGlobalVariable(raw).is_null() } {
            return None;
        }
        // SAFETY: `raw` is a non-null `GlobalVariable`, as `GlobalValue::new` requires.
        let BasicValueEnum::ArrayValue(array) =
            unsafe { GlobalValue::new(raw) }.get_initializer()?
        else {
            return None;
        };
        let BasicTypeEnum::IntType(elem) = array.get_type().get_element_type() else {
            return None;
        };
        // `as_const_string` (`LLVMGetAsString`) performs an unchecked `ConstantDataSequential`
        // downcast (as does `LLVMIsConstantString` in LLVM's C API) and reads raw element bytes.
        if elem.get_bit_width() != 8
            // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
            || unsafe { LLVMIsAConstantDataSequential(array.as_value_ref()).is_null() }
        {
            return None;
        }
        let bytes = array.as_const_string()?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    fn operand_block(
        &self,
        instruction: InstructionValue<'ctx>,
        index: u32,
        feature: UnsupportedFeature,
        message: &str,
    ) -> Result<BasicBlock<'ctx>> {
        instruction
            .get_operand(index)
            .and_then(|operand| operand.block())
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    feature,
                    format!("{message} in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
                .with_location(self.instruction_location(instruction))
                .into()
            })
    }

    fn lower_operand(&mut self, instruction: InstructionValue<'ctx>, index: u32) -> Result<Expr> {
        let value = self.operand_value(
            instruction,
            index,
            UnsupportedFeature::Instruction,
            "malformed instruction operand",
        )?;
        self.lower_value(value).map_err(|err| {
            let consumer = instruction.print_to_string().to_string();
            anyhow::anyhow!("{err} [operand of instruction: {consumer}]")
        })
    }

    /// True when `*(&slot)` may be lowered as plain `slot`.
    ///
    /// In GOTO, `*(&a[i])` is pointer arithmetic: an out-of-object `i` is a `--pointer-check`
    /// failure. Bare `a[i]` is array value selection instead: an out-of-range read is
    /// unconstrained, an out-of-range write is dropped, and only `--bounds-check` reports it.
    /// LLVM GEPs may legally step out of a subarray into its neighbour, so a bare `Index` is only
    /// kept on VLA `alloca` symbols, where CBMC cannot bound `*(&vla[i])` and reports a spurious
    /// "pointer outside object bounds"; out-of-range VLA accesses therefore rely on
    /// `--bounds-check`. `Member` and `Dereference` keep pointer semantics as long as they contain
    /// no such `Index`.
    fn is_peelable_slot(slot: &Expr) -> bool {
        match slot.value() {
            ExprValue::Symbol { .. } | ExprValue::Dereference(_) => true,
            ExprValue::Member { lhs, .. } => Self::is_peelable_slot(lhs),
            ExprValue::Index { array, .. } => {
                array.is_symbol() && matches!(array.typ(), Type::VariableArray { .. })
            }
            _ => false,
        }
    }

    fn direct_store_slot(&self, ptr: &Expr, pointee: &Type) -> Option<Expr> {
        let slot = match ptr.value() {
            ExprValue::AddressOf(slot) => slot.clone(),
            ExprValue::Typecast(inner) => match inner.value() {
                ExprValue::AddressOf(slot) => slot.clone(),
                _ => return None,
            },
            _ => return None,
        };
        (Self::is_peelable_slot(&slot) && slot.typ() == pointee).then_some(slot)
    }

    fn direct_load_pointee(&self, ptr: &Expr, pointee: &Type) -> Option<Expr> {
        let slot = match ptr.value() {
            ExprValue::AddressOf(slot) => slot.clone(),
            ExprValue::Typecast(inner) => match inner.value() {
                ExprValue::AddressOf(slot) => slot.clone(),
                _ => return None,
            },
            _ => return None,
        };
        if !Self::is_peelable_slot(&slot) {
            return None;
        }
        if slot.typ() == pointee {
            return Some(slot);
        }
        // Local pointer slots often flow through empty* before we have enough context to recover
        // their pointee type. When the access is still just `*(&slot)` and both sides are pointers,
        // a direct cast of the slot is equivalent and avoids reintroducing a dereference chain that
        // later CBMC concurrency passes treat much more pessimistically.
        (slot.typ().is_pointer() && pointee.is_pointer()).then(|| slot.cast_to(pointee.clone()))
    }

    fn assign_result(
        &mut self,
        instruction: InstructionValue<'ctx>,
        body: &mut Vec<Stmt>,
        value: Expr,
    ) -> Result<()> {
        let result = self.declare_instruction_result(instruction)?;
        body.push(Stmt::assign(
            result.clone(),
            value.cast_to(result.typ().clone()),
            self.instruction_location(instruction),
        ));
        Ok(())
    }

    /// Build a fail-closed control-flow diagnostic for the function being lowered.
    fn unsupported_control_flow(&self, message: &str, loc: Location) -> Diagnostic {
        Diagnostic::unsupported_feature(
            UnsupportedFeature::ControlFlow,
            format!("{message} in {}", self.function_name),
        )
        .with_symbol(self.function_name.clone())
        .with_location(loc)
    }

    fn unsupported_intrinsic(&self, name: &str, message: impl Into<String>) -> Diagnostic {
        Diagnostic::unsupported_feature(UnsupportedFeature::Intrinsic, message)
            .with_symbol(name.to_owned())
    }

    /// Apply the scalar bit-manipulation operation `op` to `args[0]`, lane by lane for vector
    /// overloads (whose lanes keep the operand's lane type). Other operands fail closed rather
    /// than reaching CBMC operators that reject them. A scalar result keeps `op`'s type (CBMC's
    /// bit counts are `unsigned int`); callers cast it to the LLVM type via `assign_result`.
    fn lower_int_unary(
        &self,
        callee_name: &str,
        args: &[Expr],
        op: impl Fn(Expr) -> Expr,
    ) -> Result<Expr> {
        let value = args
            .first()
            .ok_or_else(|| self.unsupported_intrinsic(callee_name, "missing operand"))?;
        let typ = value.typ();
        match typ.base_type() {
            Some(lane) if typ.is_vector() && lane.is_integer() => self.map_lanes(typ, |i| {
                Ok(op(self.aggregate_component(value.clone(), i)?).cast_to(lane.clone()))
            }),
            _ if typ.is_integer() => Ok(op(value.clone())),
            _ => Err(self
                .unsupported_intrinsic(callee_name, "expects an integer or integer vector operand")
                .into()),
        }
    }

    fn validate_inline_asm_model_signature(
        &mut self,
        instruction: InstructionValue<'ctx>,
        model: &str,
        function: &Expr,
        arguments: &[Expr],
    ) -> Result<()> {
        let typ = function.typ();
        let parameters = typ
            .parameters()
            .ok_or_else(|| anyhow::anyhow!("inline asm model `{model}` is not a function"))?;
        if typ.is_variadic_code() || parameters.len() != arguments.len() {
            anyhow::bail!(
                "inline asm model `{model}` has an incompatible signature: expected {} fixed arguments, found {}{}",
                arguments.len(),
                parameters.len(),
                if typ.is_variadic_code() {
                    " plus variadic arguments"
                } else {
                    ""
                }
            );
        }
        for (index, (parameter, argument)) in parameters.iter().zip(arguments).enumerate() {
            if !Self::inline_asm_types_compatible(parameter.typ(), argument.typ()) {
                anyhow::bail!(
                    "inline asm model `{model}` argument {index} has type {:?}, expected {:?}",
                    parameter.typ(),
                    argument.typ()
                );
            }
        }
        let expected_return = if instruction.get_type().is_void_type() {
            Type::empty()
        } else {
            self.declare_instruction_result(instruction)?.typ().clone()
        };
        let actual_return = typ.return_type().cloned().unwrap_or_else(Type::empty);
        if !Self::inline_asm_types_compatible(&actual_return, &expected_return) {
            anyhow::bail!(
                "inline asm model `{model}` returns {:?}, expected {:?}",
                actual_return,
                expected_return
            );
        }
        Ok(())
    }

    fn inline_asm_types_compatible(model: &Type, asm: &Type) -> bool {
        // LLVM 22 uses opaque pointers, while pointee recovery gives the GOTO
        // representation extra local type information. Any two lowered pointer
        // types therefore correspond to the same LLVM `ptr` signature type.
        model == asm || (model.is_pointer() && asm.is_pointer())
    }

    fn instruction_location(&self, instruction: InstructionValue<'ctx>) -> Location {
        util::instruction_location(instruction, &self.function_name)
    }

    fn lowered_return_type(&self) -> Type {
        self.symbols
            .lookup(self.function_name.as_str())
            .and_then(|symbol| symbol.typ.return_type().cloned())
            .unwrap_or_else(Type::empty)
    }

    fn block_location(&self, block: BasicBlock<'ctx>) -> Location {
        for instruction in block.get_instructions() {
            let location = self.instruction_location(instruction);
            if !location.is_none() {
                return location;
            }
        }
        Location::none()
    }

    fn function_location(&self) -> Location {
        util::function_location(self.function)
    }

    fn current_location(&self) -> Location {
        self.current_block
            .map(|block| self.block_location(block))
            .unwrap_or_else(|| self.function_location())
    }

    fn int_type(&self, typ: &Type, signed: bool) -> Result<Type> {
        // LLVM `i1` currently lowers to `c_bool` for general scalar use, but integer LLVM
        // operations interpret that value as a 1-bit two's-complement or unsigned integer where
        // `true` is `-1` (signed) or `1` (unsigned) and `false` is `0`. Keep `bool` here as a
        // defensive fallback in case an earlier lowering step already normalized the value to CBMC's
        // native boolean type.
        if typ.is_c_bool() || typ.is_bool() {
            return Ok(if signed {
                Type::signed_int(1_u32)
            } else {
                Type::unsigned_int(1_u32)
            });
        }
        let converted = if signed {
            typ.to_signed()
        } else {
            typ.to_unsigned()
        };
        converted.ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("expected integer type in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
            .into()
        })
    }

    fn signed_view(&self, expr: Expr) -> Result<Expr> {
        let typ = self.int_type(expr.typ(), true)?;
        Ok(expr.cast_to(typ))
    }

    fn const_field_index(&self, expr: &Expr, typ: &Type) -> Result<usize> {
        let index = expr.int_constant_value().ok_or_else(|| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "only constant struct GEP indices are currently supported in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
        })?;
        let index = usize::try_from(index).map_err(|_| {
            Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!("invalid negative GEP field index in {}", self.function_name),
            )
            .with_symbol(self.function_name.clone())
        })?;
        if typ
            .lookup_field(format!("field{index}"), self.symbols)
            .is_none()
        {
            return Err(Diagnostic::unsupported_feature(
                UnsupportedFeature::Instruction,
                format!(
                    "GEP field index {index} out of range in {}",
                    self.function_name
                ),
            )
            .with_symbol(self.function_name.clone())
            .into());
        }
        Ok(index)
    }

    fn block_label(&self, block: BasicBlock<'ctx>) -> Result<&str> {
        self.block_labels
            .get(&block)
            .map(String::as_str)
            .ok_or_else(|| {
                Diagnostic::unsupported_feature(
                    UnsupportedFeature::ControlFlow,
                    format!("missing basic block label in {}", self.function_name),
                )
                .with_symbol(self.function_name.clone())
                .into()
            })
    }

    fn insert_pending_aggregate_symbols(&mut self) {
        // Body lowering can discover fresh aggregate tags (for example anonymous struct
        // temporaries). Flush them immediately so subsequent expression construction can
        // resolve their fields through the symbol table.
        for symbol in self.types.take_aggregate_symbols() {
            if self.symbols.lookup(symbol.name).is_none() {
                self.symbols.insert(symbol);
            }
        }
    }
}

/// CBMC builtins that its C typechecker resolves to expressions (`do_special_functions` in
/// `c_typecheck_expr.cpp`) and that have no lowering in `try_lower_cprover_builtin`, so calls to
/// them fail closed. Names without the `__CPROVER_` prefix.
#[rustfmt::skip]
const UNLOWERED_EXPRESSION_BUILTINS: &[&str] = &[
    // Pointers and memory.
    "is_invalid_pointer", "LIVE_OBJECT", "WRITEABLE_OBJECT", "is_fresh",
    "pointer_equals", "pointer_in_range", "pointer_in_range_dfcc", "separate", "allocate",
    "buffer_size", "get_may", "get_must",
    // Contracts.
    "obeys_contract", "old", "loop_entry",
    // Strings and lists.
    "is_cstring", "cstrlen", "is_zero_string", "zero_string_length", "is_list", "is_dll",
    "is_cyclic_dll", "is_sentinel_dll",
    // Arithmetic and floating point.
    "abs", "labs", "llabs", "imaxabs", "fabs", "fabsf", "fabsl", "fma", "fmaf", "fmal", "fmod",
    "fmodf", "fmodl", "remainder", "remainderf", "remainderl", "isnanld", "isinfld", "isfiniteld",
    "isnormalf", "isnormald", "isnormalld", "signf", "signd", "signld", "inf", "inff", "infl",
    "fpclassify",
    "round_to_integralf", "round_to_integrald", "round_to_integralld", "overflow_plus",
    "overflow_minus", "overflow_mult", "overflow_shl", "overflow_unary_minus",
    "saturating_plus", "saturating_minus",
    // Other.
    "enum_is_in_range", "equal", "typed_target",
];

/// Emit `stmts` only when `len` is nonzero.
fn push_if_nonzero(body: &mut Vec<Stmt>, len: &Expr, stmts: Vec<Stmt>, loc: Location) {
    if stmts.is_empty() {
        return;
    }
    match len.int_constant_value() {
        Some(n) if n == 0.into() => {}
        Some(_) => body.extend(stmts),
        // `cast_to(bool)` is `!= 0` for a bitvector and also covers an `i1` length (`c_bool`).
        None => {
            let block = Stmt::block(stmts, loc);
            body.push(Stmt::if_then_else(
                len.clone().cast_to(Type::bool()),
                block,
                None,
                loc,
            ));
        }
    }
}

/// Unwinding where LLVM makes it undefined: fail, and end the path.
fn unwind_undefined(message: &str, loc: Location) -> Stmt {
    Stmt::block(
        vec![
            Stmt::assert_false("unwind", message, loc),
            Stmt::assume(Expr::bool_false(), loc),
        ],
        loc,
    )
}

fn is_nounwind(function: FunctionValue<'_>) -> bool {
    let nounwind = Attribute::get_named_enum_kind_id("nounwind");
    function
        .get_enum_attribute(AttributeLoc::Function, nounwind)
        .is_some()
}

/// Calls that are assertion failures, as `(property, message)`: each lowers to `ASSERT false`.
/// The list is explicit; there is no heuristic such as `noreturn`, which also covers `exit`.
fn failure_hook(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "llvm.trap" => Some(("trap", "llvm.trap")),
        "llvm.debugtrap" => Some(("trap", "llvm.debugtrap")),
        // `-fsanitize-trap`: the check kind operand is ignored; the location identifies it.
        "llvm.ubsantrap" => Some(("trap", "llvm.ubsantrap")),
        // glibc/musl `<assert.h>`. CBMC special-cases calls to it by name and requires a
        // string literal argument, so a call to an undefined one must never be emitted as-is.
        "__assert_fail" => Some(("assertion", "C assert failure")),
        _ if is_rust_panic_symbol(name) => Some(("panic", "Rust panic")),
        _ => None,
    }
}

/// Recognize Rust's cold panic entry points in `core` across both v0 (`_R...`) and legacy
/// (`_ZN...E`) symbol mangling.
fn is_rust_panic_symbol(name: &str) -> bool {
    if let Some(rest) = name
        .strip_prefix("_ZN4core")
        .and_then(|s| s.strip_suffix('E'))
    {
        return is_rust_core_panic_path(rest);
    }
    let Some(rest) = name.strip_prefix("_R") else {
        return false;
    };
    let rest = rest.strip_prefix('I').unwrap_or(rest);
    let Some(mut rest) = rest.strip_prefix("NvNt") else {
        return false;
    };
    while let Some(next) = rest.strip_prefix("Nt") {
        rest = next;
    }
    let Some(mut rest) = rest.strip_prefix('C') else {
        return false;
    };
    if let Some(after_s) = rest.strip_prefix('s') {
        let Some((_, after_underscore)) = after_s.split_once('_') else {
            return false;
        };
        rest = after_underscore;
    }
    rest.strip_prefix("4core")
        .is_some_and(is_rust_core_panic_path)
}

/// `rest` is the path below `core`, as length-prefixed identifiers. All of `core::panicking` is a
/// panic; outside it, only the listed functions are.
fn is_rust_core_panic_path(rest: &str) -> bool {
    const PANIC_FNS: &[&str] = &[
        "5slice5index16slice_index_fail",
        "6result13unwrap_failed",
        "6option13unwrap_failed",
        "6option13expect_failed",
    ];
    if let Some(tail) = rest.strip_prefix("9panicking") {
        return tail.as_bytes().first().is_some_and(u8::is_ascii_digit);
    }
    // Legacy mangling appends a `17h<hash>` disambiguator.
    PANIC_FNS.iter().any(|path| {
        rest.strip_prefix(path)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with("17h"))
    })
}

#[cfg(test)]
mod tests;
