// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! Global-variable lowering and constant initializer handling.
//!
//! Global lowering is also the shared lowering path for LLVM constant
//! expressions. Keeping those cases in one place avoids a second,
//! partially-overlapping constant evaluator for globals versus instruction
//! operands.

use cprover_bindings::goto_program::{Expr, Location, SymbolTable, Type};
use inkwell::llvm_sys::LLVMOpcode;
use inkwell::llvm_sys::LLVMTypeKind;
use inkwell::llvm_sys::core::{
    LLVMConstBitCast, LLVMConstIntGetZExtValue, LLVMGetAggregateElement, LLVMGetConstOpcode,
    LLVMGetElementType, LLVMGetGEPSourceElementType, LLVMGetIntTypeWidth, LLVMGetNumOperands,
    LLVMGetOperand, LLVMGetTypeKind, LLVMIsAConstant, LLVMIsAConstantExpr, LLVMIsAConstantInt,
    LLVMIsAGlobalVariable, LLVMStructGetTypeAtIndex,
};
use inkwell::llvm_sys::prelude::LLVMTypeRef;
use inkwell::llvm_sys::target::{LLVMABISizeOfType, LLVMOffsetOfElement};
use inkwell::types::{AnyTypeEnum, AsTypeRef, BasicTypeEnum};
use inkwell::values::{
    AnyValue, ArrayValue, AsValueRef, BasicValueEnum, FloatValue, FunctionValue, GlobalValue,
    IntValue, PointerValue, StructValue, VectorValue,
};

use super::Diagnostic;
use super::analysis::contains_scalable_vector;
use super::types::TypeLowerer;

/// Lowers LLVM global initializers into GOTO expressions.
///
/// Unsupported constant-expression forms fail closed here instead of being
/// pre-classified elsewhere, so the supported surface is defined by the code
/// that actually lowers it.
#[derive(Debug, Default)]
pub struct GlobalLowerer;

impl GlobalLowerer {
    /// Lower one LLVM constant initializer.
    pub fn lower_initializer<'ctx>(
        &mut self,
        symbol: &str,
        value: BasicValueEnum<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if unsafe { LLVMIsAConstant(value.as_value_ref()) }.is_null() {
            return Err(self.unsupported(symbol, "expected constant initializer"));
        }
        if is_constant_expr(value.as_value_ref()) {
            return self.lower_const_expr(symbol, value, typ, lowerer, symbols, location);
        }

        match value {
            BasicValueEnum::IntValue(value) => self.lower_int(symbol, value, typ),
            BasicValueEnum::FloatValue(value) => self.lower_float(symbol, value),
            BasicValueEnum::PointerValue(value) => {
                self.lower_pointer(symbol, value, typ, lowerer, symbols, location)
            }
            BasicValueEnum::ArrayValue(value) => {
                self.lower_array(symbol, value, typ, lowerer, symbols, location)
            }
            BasicValueEnum::StructValue(value) => {
                self.lower_struct(symbol, value, typ, lowerer, symbols, location)
            }
            BasicValueEnum::VectorValue(value) => {
                self.lower_vector(symbol, value, typ, lowerer, symbols, location)
            }
            BasicValueEnum::ScalableVectorValue(_) => {
                Err(self.unsupported(symbol, "unsupported scalable vector initializer"))
            }
        }
    }

    fn lower_const_expr<'ctx>(
        &mut self,
        symbol: &str,
        value: BasicValueEnum<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        // Reuse initializer lowering recursively for constant-expression operands so globals,
        // constant call arguments, and other folded LLVM values share one fail-closed path.
        let raw = value.as_value_ref();
        let operands = self.value_operands(raw);

        // SAFETY: callers check `is_constant_expr(raw)`; `LLVMGetConstOpcode` needs a ConstantExpr.
        match unsafe { LLVMGetConstOpcode(raw) } {
            LLVMOpcode::LLVMBitCast => {
                let operand =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                // Like the instruction: reinterpret floating-point bits rather than convert the
                // value (LLVM guarantees equal widths); other bitcasts are same-type or rejected.
                if operand.typ().is_floating_point() || typ.is_floating_point() {
                    return Ok(operand.transmute_to(typ.clone(), symbols));
                }
                if !operand.can_cast_to(typ) {
                    return Err(self.unsupported(symbol, "unsupported constant vector bitcast"));
                }
                Ok(operand.cast_to(typ.clone()))
            }
            LLVMOpcode::LLVMAddrSpaceCast
            | LLVMOpcode::LLVMPtrToInt
            | LLVMOpcode::LLVMPtrToAddr
            | LLVMOpcode::LLVMIntToPtr
            | LLVMOpcode::LLVMTrunc => Ok(self
                .lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?
                .cast_to(typ.clone())),
            LLVMOpcode::LLVMAdd => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).plus(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMSub => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).sub(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMXor => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).bitxor(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMAnd => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).bitand(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMOr => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).bitor(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMShl => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).shl(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMLShr => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).lshr(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMAShr => {
                let lhs =
                    self.lower_const_operand(symbol, &operands, 0, lowerer, symbols, location)?;
                let rhs =
                    self.lower_const_operand(symbol, &operands, 1, lowerer, symbols, location)?;
                Ok(lhs.cast_to(typ.clone()).ashr(rhs.cast_to(typ.clone())))
            }
            LLVMOpcode::LLVMGetElementPtr => match value {
                BasicValueEnum::PointerValue(value) => {
                    self.lower_const_gep(symbol, value, typ, lowerer, symbols, location)
                }
                _ => Err(self.unsupported(symbol, "non-pointer GEP constant expression")),
            },
            opcode => Err(self.unsupported(
                symbol,
                format!("unsupported constant expression opcode {opcode:?}"),
            )),
        }
    }

    fn lower_const_operand<'ctx>(
        &mut self,
        symbol: &str,
        operands: &[BasicValueEnum<'ctx>],
        index: usize,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        let operand = operands
            .get(index)
            .copied()
            .ok_or_else(|| self.unsupported(symbol, "malformed constant expression"))?;
        let operand_type = lowerer.lower_basic(operand.get_type())?;
        self.lower_initializer(symbol, operand, &operand_type, lowerer, symbols, location)
    }

    fn lower_int<'ctx>(
        &self,
        symbol: &str,
        value: IntValue<'ctx>,
        typ: &Type,
    ) -> std::result::Result<Expr, Diagnostic> {
        let bits = value.get_type().get_bit_width();

        if value.is_null() || value.is_undef() {
            return Ok(typ.zero());
        }

        if bits == 1 {
            return Ok(Expr::c_bool_constant(
                value
                    .get_zero_extended_constant()
                    .ok_or_else(|| self.unsupported(symbol, "expected constant i1"))?
                    != 0,
            ));
        }

        if let Some(value) = value.get_zero_extended_constant() {
            return Ok(Expr::int_constant(value, typ.clone()));
        }

        // LLVM's C API only exposes direct ConstantInt extractors up to 64 bits. Current LLVM
        // textual printing formats wider ConstantInt values as "<type> <decimal>", e.g.
        // "i128 -1", so parse just the final decimal token in this rare wider-than-u64 path.
        let rendered = value.print_to_string().to_string();
        if bits <= 128
            && let Some(literal) = rendered.split_whitespace().last()
        {
            if let Ok(value) = literal.parse::<u128>() {
                return Ok(Expr::int_constant(value, typ.clone()));
            }
            if let Ok(value) = literal.parse::<i128>() {
                return Ok(Expr::int_constant(value as u128, typ.clone()));
            }
        }

        Err(self.unsupported(
            symbol,
            format!("expected constant integer initializer: {rendered}"),
        ))
    }

    fn lower_float<'ctx>(
        &self,
        symbol: &str,
        value: FloatValue<'ctx>,
    ) -> std::result::Result<Expr, Diagnostic> {
        if value.is_null() || value.is_undef() {
            return Ok(match value.get_type().get_bit_width() {
                16 => Type::float16().zero(),
                32 => Type::float().zero(),
                64 => Type::double().zero(),
                128 => Type::float128().zero(),
                bits => {
                    return Err(self
                        .unsupported(symbol, format!("unsupported floating-point width {bits}")));
                }
            });
        }

        let (constant, _) = value
            .get_constant()
            .ok_or_else(|| self.unsupported(symbol, "expected constant float initializer"))?;

        match value.get_type().get_bit_width() {
            // `get_constant` widens to f64, which quiets a signaling NaN: take the exact bits.
            32 => {
                let i32_type = value.get_type().get_context().i32_type();
                // SAFETY: `get_constant` succeeded, so `value` is a 32-bit ConstantFP; bitcasting
                // it to `i32` is a valid same-width cast.
                let bits =
                    unsafe { LLVMConstBitCast(value.as_value_ref(), i32_type.as_type_ref()) };
                // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
                if unsafe { LLVMIsAConstantInt(bits) }.is_null() {
                    return Err(self.unsupported(symbol, "expected foldable f32 constant"));
                }
                // SAFETY: `bits` is a ConstantInt, checked above.
                let bits = unsafe { LLVMConstIntGetZExtValue(bits) } as u32;
                Ok(Expr::float_constant_from_bitpattern(bits))
            }
            64 => Ok(Expr::double_constant(constant)),
            bits => Err(self.unsupported(
                symbol,
                format!("unsupported non-zero floating-point initializer width {bits}"),
            )),
        }
    }

    fn lower_pointer<'ctx>(
        &mut self,
        symbol: &str,
        value: PointerValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        if value.is_null() || value.is_undef() {
            return Ok(typ.zero());
        }

        if let Some(expr) = self.lower_symbol_address(value, typ, lowerer, symbols, location)? {
            return Ok(expr);
        }

        if is_constant_expr(value.as_value_ref()) {
            return self.lower_const_pointer_expr(symbol, value, typ, lowerer, symbols, location);
        }

        Err(self.unsupported(symbol, "unsupported non-null pointer initializer"))
    }

    fn lower_array<'ctx>(
        &mut self,
        symbol: &str,
        value: ArrayValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        if value.is_null() || value.is_undef() {
            return Ok(typ.zero_initializer(symbols));
        }

        let elems =
            self.lower_aggregate_elements(symbol, value.into(), lowerer, symbols, location)?;
        Ok(Expr::array_expr(typ.clone(), elems))
    }

    fn lower_struct<'ctx>(
        &mut self,
        symbol: &str,
        value: StructValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        if value.is_null() || value.is_undef() {
            return Ok(typ.zero_initializer(symbols));
        }

        let fields = value
            .get_fields()
            .map(|field| {
                let field_type = lowerer.lower_basic(field.get_type())?;
                self.lower_initializer(symbol, field, &field_type, lowerer, symbols, location)
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(Expr::struct_expr_from_values(typ.clone(), fields, symbols))
    }

    fn lower_vector<'ctx>(
        &mut self,
        symbol: &str,
        value: VectorValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        if value.is_null() || value.is_undef() {
            return Ok(typ.zero_initializer(symbols));
        }

        let elems =
            self.lower_aggregate_elements(symbol, value.into(), lowerer, symbols, location)?;

        // `<N x ptr>` lowers to an array; see `TypeLowerer::lower_any`.
        Ok(if typ.is_array() {
            Expr::array_expr(typ.clone(), elems)
        } else {
            Expr::vector_expr(typ.clone(), elems)
        })
    }

    fn lower_aggregate_elements<'ctx>(
        &mut self,
        symbol: &str,
        value: BasicValueEnum<'ctx>,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Vec<Expr>, Diagnostic> {
        let (len, element_type) = match value.get_type() {
            BasicTypeEnum::ArrayType(t) => (t.len(), t.get_element_type()),
            BasicTypeEnum::VectorType(t) => (t.get_size(), t.get_element_type()),
            _ => return Err(self.unsupported(symbol, "expected an array or vector constant")),
        };
        let elem_type = lowerer.lower_basic(element_type)?;
        // `LLVMGetAggregateElement` handles `ConstantDataSequential` and `ConstantArray` /
        // `ConstantVector` (lanes that are `undef`, `poison`, `i1`, or constant expressions)
        // alike, without calling `as_const_string` (`LLVMGetAsString`) or
        // `get_element_as_constant`.
        (0..len)
            .map(|index| {
                let elem = self.aggregate_element(symbol, value.as_value_ref(), index)?;
                self.lower_initializer(symbol, elem, &elem_type, lowerer, symbols, location)
            })
            .collect()
    }

    fn unsupported(&self, symbol: &str, message: impl Into<String>) -> Diagnostic {
        Diagnostic::unsupported_initializer(message).with_symbol(symbol)
    }

    fn lower_symbol_address<'ctx>(
        &mut self,
        value: PointerValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Option<Expr>, Diagnostic> {
        // Clang emits common C++ entry-point aliases like `D1 -> D2`. Follow aliases to their
        // aliasee so the rest of constant-pointer lowering can stay in terms of real symbols.
        let raw = super::unwrap_global_alias(value.as_value_ref());

        // SAFETY: `raw` is live and non-null (the verifier requires aliasees); `FunctionValue::new`
        // and `LLVMIsA*` check the value kind and return `None`/null on mismatch.
        let symbol_expr = if let Some(function) = unsafe { FunctionValue::new(raw) } {
            let name = function.get_name().to_string_lossy();
            // Reuse the canonical symbol table entry so the `Symbol` expression inside
            // `address_of(fn)` carries the exact pointer-hinted `Type::Code` that CBMC's
            // `remove_function_pointers` and `pointer_logict` expect.
            if let Some(symbol) = symbols.lookup(name.as_ref()) {
                symbol.to_expr()
            } else {
                let code = lowerer.lower_function(function.get_type())?;
                Expr::symbol_expression(name.into_owned(), code)
            }
        } else if unsafe { !LLVMIsAGlobalVariable(raw).is_null() } {
            // SAFETY: `raw` is a non-null GlobalVariable, checked above.
            self.global_symbol_expr(unsafe { GlobalValue::new(raw) }, lowerer, symbols)?
        } else {
            return Ok(None);
        };

        Ok(Some(
            symbol_expr
                .with_location(*location)
                .address_of()
                .with_location(*location)
                .cast_to(typ.clone()),
        ))
    }

    fn global_symbol_expr<'ctx>(
        &self,
        global: GlobalValue<'ctx>,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
    ) -> std::result::Result<Expr, Diagnostic> {
        let name = global.get_name().to_string_lossy();
        if let Some(symbol) = symbols.lookup(name.as_ref()) {
            Ok(symbol.to_expr())
        } else {
            let object_type = lowerer.lower_any(global.get_value_type())?;
            Ok(Expr::symbol_expression(name.into_owned(), object_type))
        }
    }

    fn lower_const_pointer_expr<'ctx>(
        &mut self,
        symbol: &str,
        value: PointerValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        // SAFETY: the caller checks `is_constant_expr`; `LLVMGetConstOpcode` needs a ConstantExpr.
        match unsafe { LLVMGetConstOpcode(value.as_value_ref()) } {
            LLVMOpcode::LLVMBitCast | LLVMOpcode::LLVMAddrSpaceCast => {
                let operand = self
                    .value_operands(value.as_value_ref())
                    .into_iter()
                    .next()
                    .ok_or_else(|| {
                        self.unsupported(symbol, "malformed pointer cast initializer")
                    })?;
                let operand = match operand {
                    BasicValueEnum::PointerValue(operand) => operand,
                    _ => {
                        return Err(
                            self.unsupported(symbol, "unsupported non-pointer cast initializer")
                        );
                    }
                };
                Ok(self
                    .lower_pointer(symbol, operand, typ, lowerer, symbols, location)?
                    .cast_to(typ.clone()))
            }
            LLVMOpcode::LLVMGetElementPtr => {
                self.lower_const_gep(symbol, value, typ, lowerer, symbols, location)
            }
            opcode => Err(self.unsupported(
                symbol,
                format!("unsupported constant pointer expression opcode {opcode:?}"),
            )),
        }
    }

    fn lower_const_gep<'ctx>(
        &mut self,
        symbol: &str,
        value: PointerValue<'ctx>,
        typ: &Type,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<Expr, Diagnostic> {
        let operands = self.value_operands(value.as_value_ref());
        let (base, indexes) = operands
            .split_first()
            .ok_or_else(|| self.unsupported(symbol, "malformed constant GEP initializer"))?;
        let (mut current, root_type) =
            self.lower_gep_root(symbol, *base, lowerer, symbols, location)?;
        // SAFETY: callers pass a constant expression with opcode GetElementPtr, a GEPOperator.
        let src_type = unsafe { LLVMGetGEPSourceElementType(value.as_value_ref()) };
        let indexes = indexes
            .iter()
            .map(|&index| self.constant_index(symbol, index, symbols))
            .collect::<std::result::Result<Vec<_>, _>>()?;

        // Walk the root's GOTO type only where it steps like the source type: index 0 into the
        // root's own type, or any index into an array of the source type (vtables, RTTI), except
        // bytes, which take the `char *` path below. The GOTO type must match too: a pointer-slot
        // table is `[N x i8]` lowered as `void *[M]`.
        let same_root = root_type.as_type_ref() == src_type;
        // SAFETY: `&&` checks the type kind before `LLVMGetIntTypeWidth` (integer) and
        // `LLVMGetElementType` (array); `LLVMGetTypeKind` accepts any type.
        let array_of_src = unsafe {
            !(LLVMGetTypeKind(src_type) == LLVMTypeKind::LLVMIntegerTypeKind
                && LLVMGetIntTypeWidth(src_type) == 8)
                && LLVMGetTypeKind(root_type.as_type_ref()) == LLVMTypeKind::LLVMArrayTypeKind
                && LLVMGetElementType(root_type.as_type_ref()) == src_type
        };
        if ((same_root && indexes.first().copied().unwrap_or(0) == 0) || array_of_src)
            && lowerer.lower_any(root_type).ok().as_ref() == Some(current.typ())
        {
            for &index in &indexes[usize::from(same_root).min(indexes.len())..] {
                let current_type = current.typ().clone();
                if current_type.is_array_like() || current_type.is_vector() {
                    current = current.index(Expr::int_constant(index, Type::ssize_t()));
                } else if current_type.is_struct_like()
                    && let Ok(index) = u32::try_from(index)
                {
                    current = current.member(format!("field{index}"), symbols);
                } else {
                    return Err(self.unsupported(
                        symbol,
                        format!("unsupported constant GEP step on type {current_type:?}"),
                    ));
                }
            }
            return Ok(current
                .address_of()
                .with_location(*location)
                .cast_to(typ.clone()));
        }

        // Otherwise fold the indices to a byte offset through the data layout. Use direct pointer
        // arithmetic (`char* + N`) rather than array indexing (`char*[N]` =
        // `address_of(*(char*+N))`): the index/address_of round-trip creates a pointer that CBMC
        // tracks as a 1-byte object, and goto-instrument then statically proves wider accesses at
        // large offsets out of bounds (`ASSERT false`). Direct `+N` keeps the object's bounds.
        let n = self.const_gep_offset(symbol, src_type, &indexes, lowerer, symbols)?;
        let char_ptr = current.address_of().cast_to(Type::c_char().to_pointer());
        let result = if n == 0 {
            char_ptr
        } else {
            char_ptr.plus(Expr::int_constant(n, Type::ssize_t()))
        };
        Ok(result.with_location(*location).cast_to(typ.clone()))
    }

    /// The byte offset of constant GEP `indexes` over `src_type`, wrapped to the pointer width.
    fn const_gep_offset(
        &self,
        symbol: &str,
        mut src_type: LLVMTypeRef,
        indexes: &[i64],
        lowerer: &TypeLowerer,
        symbols: &SymbolTable,
    ) -> std::result::Result<i64, Diagnostic> {
        let td = lowerer.target_data().as_mut_ptr();
        // LLVM aborts on the size of a scalable vector; every type below is nested in `src_type`.
        if contains_scalable_vector(src_type) {
            return Err(self.unsupported(symbol, "constant GEP over a scalable vector"));
        }
        let mut offset = 0_i64;
        for (position, &index) in indexes.iter().enumerate() {
            // SAFETY: `LLVMGetTypeKind` accepts any type.
            let kind = unsafe { LLVMGetTypeKind(src_type) };
            let stride = if position == 0 {
                // SAFETY: `td` is live; the verifier guarantees a sized GEP source type, and
                // scalable vectors were rejected above.
                unsafe { LLVMABISizeOfType(td, src_type) }
            } else if kind == LLVMTypeKind::LLVMArrayTypeKind {
                // SAFETY: `src_type` is an array type.
                src_type = unsafe { LLVMGetElementType(src_type) };
                // SAFETY: elements of a sized array are sized; `td` is live.
                unsafe { LLVMABISizeOfType(td, src_type) }
            } else if kind == LLVMTypeKind::LLVMStructTypeKind
                && let Ok(field) = u32::try_from(index)
            {
                // SAFETY: `src_type` is a struct, and the verifier guarantees in-range GEP struct
                // indices, so `field` < its element count; `td` is live.
                let field_offset = unsafe { LLVMOffsetOfElement(td, src_type, field) };
                offset = offset.wrapping_add(field_offset as i64);
                // SAFETY: `field` < the element count of struct `src_type`, as above.
                src_type = unsafe { LLVMStructGetTypeAtIndex(src_type, field) };
                continue;
            } else {
                return Err(self.unsupported(symbol, "unsupported constant GEP step"));
            };
            offset = offset.wrapping_add(index.wrapping_mul(stride as i64));
        }
        let shift = 64 - symbols.machine_model().pointer_width;
        Ok(offset << shift >> shift)
    }

    fn lower_gep_root<'ctx>(
        &mut self,
        symbol: &str,
        base: BasicValueEnum<'ctx>,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<(Expr, AnyTypeEnum<'ctx>), Diagnostic> {
        match base {
            BasicValueEnum::PointerValue(base) => {
                self.lower_gep_root_pointer(symbol, base, lowerer, symbols, location)
            }
            _ => Err(self.unsupported(symbol, "unsupported constant GEP base")),
        }
    }

    fn lower_gep_root_pointer<'ctx>(
        &mut self,
        symbol: &str,
        value: PointerValue<'ctx>,
        lowerer: &mut TypeLowerer,
        symbols: &SymbolTable,
        location: &Location,
    ) -> std::result::Result<(Expr, AnyTypeEnum<'ctx>), Diagnostic> {
        let raw = value.as_value_ref();

        // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
        if unsafe { !LLVMIsAGlobalVariable(raw).is_null() } {
            // SAFETY: `raw` is a non-null GlobalVariable, checked above.
            let global = unsafe { GlobalValue::new(raw) };
            let expr = self.global_symbol_expr(global, lowerer, symbols)?;
            return Ok((expr.with_location(*location), global.get_value_type()));
        }

        if is_constant_expr(value.as_value_ref()) {
            // SAFETY: `raw` is a ConstantExpr, checked above.
            match unsafe { LLVMGetConstOpcode(raw) } {
                LLVMOpcode::LLVMBitCast | LLVMOpcode::LLVMAddrSpaceCast => {
                    let operand =
                        self.value_operands(raw).into_iter().next().ok_or_else(|| {
                            self.unsupported(symbol, "malformed constant GEP base")
                        })?;
                    return self.lower_gep_root(symbol, operand, lowerer, symbols, location);
                }
                _ => {}
            }
        }

        Err(self.unsupported(symbol, "unsupported constant GEP base"))
    }

    fn value_operands<'ctx>(
        &self,
        value: inkwell::llvm_sys::prelude::LLVMValueRef,
    ) -> Vec<BasicValueEnum<'ctx>> {
        // SAFETY: callers pass ConstantExprs, which are Users; `index` < the operand count, and
        // constant-expression operands are constants of first-class (basic) type.
        (0..unsafe { LLVMGetNumOperands(value) as u32 })
            .map(|index| unsafe { BasicValueEnum::new(LLVMGetOperand(value, index)) })
            .collect()
    }

    fn aggregate_element<'ctx>(
        &self,
        symbol: &str,
        value: inkwell::llvm_sys::prelude::LLVMValueRef,
        index: u32,
    ) -> std::result::Result<BasicValueEnum<'ctx>, Diagnostic> {
        // SAFETY: `lower_initializer` checked that `value` is a Constant, as
        // `LLVMGetAggregateElement` requires; it returns null for an out-of-range `index`.
        let elem = unsafe { LLVMGetAggregateElement(value, index) };
        if elem.is_null() {
            Err(self.unsupported(symbol, "missing aggregate element"))
        } else {
            // SAFETY: `elem` is a non-null element of an array or vector of basic type.
            Ok(unsafe { BasicValueEnum::new(elem) })
        }
    }

    /// A constant GEP index, sign-extended or truncated to the pointer width as LLVM does to the
    /// index width (on ILP32, `2^32 + 4` is `4`).
    fn constant_index<'ctx>(
        &self,
        symbol: &str,
        value: BasicValueEnum<'ctx>,
        symbols: &SymbolTable,
    ) -> std::result::Result<i64, Diagnostic> {
        let BasicValueEnum::IntValue(value) = value else {
            return Err(self.unsupported(symbol, "expected integer constant GEP index"));
        };
        let index = value
            .get_sign_extended_constant()
            .ok_or_else(|| self.unsupported(symbol, "expected constant GEP index"))?;
        let shift = 64 - symbols.machine_model().pointer_width;
        Ok(index << shift >> shift)
    }
}

fn is_constant_expr(value: inkwell::llvm_sys::prelude::LLVMValueRef) -> bool {
    // SAFETY: `LLVMIsA*` accepts any value and returns null on mismatch.
    unsafe { !LLVMIsAConstantExpr(value).is_null() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translator::types::TypeLowerer;
    use cprover_bindings::goto_program::SymbolTable;
    use inkwell::context::Context;
    use inkwell::values::BasicValue;

    #[test]
    fn lowers_integer_initializer() {
        let context = Context::create();
        let value = context
            .i32_type()
            .const_int(42, false)
            .as_basic_value_enum();
        let mut lowerer = TypeLowerer::default();
        let expr = GlobalLowerer
            .lower_initializer(
                "g",
                value,
                &Type::unsigned_int(32_u32),
                &mut lowerer,
                &SymbolTable::new(crate::util::machine_model(
                    crate::MachineModel::Lp64,
                    "x86_64".to_owned(),
                    false,
                )),
                &Location::none(),
            )
            .expect("failed to lower integer initializer");

        assert_eq!(expr.int_constant_value().expect("constant"), 42.into());
    }

    #[test]
    fn rejects_non_constant_initializer() {
        let context = Context::create();
        let module = context.create_module("m");
        let array = context.struct_type(&[context.i32_type().into()], false);
        let function = module.add_function(
            "f",
            context.void_type().fn_type(&[array.into()], false),
            None,
        );
        let value = function.get_nth_param(0).expect("parameter");
        let mut lowerer = TypeLowerer::default();
        let typ = Type::unsigned_int(32_u32);
        let symbols = SymbolTable::new(crate::util::machine_model(
            crate::MachineModel::Lp64,
            "x86_64".to_owned(),
            false,
        ));
        let result = GlobalLowerer.lower_initializer(
            "g",
            value,
            &typ,
            &mut lowerer,
            &symbols,
            &Location::none(),
        );
        assert!(result.is_err());
    }
}
