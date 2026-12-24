// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

//! LLVM type lowering into CBMC GOTO types.
//!
//! LLVM's type system does not map directly onto CBMC's:
//!
//! - integers are signless in LLVM but signedness matters in GOTO types
//! - opaque pointers need a recovered pointee type to avoid collapsing
//!   everything to `void *`
//! - named and anonymous aggregates must become stable GOTO type symbols
//!
//! This module handles those mismatches and records any aggregate symbols that
//! must be inserted into the symbol table before later expressions can refer to
//! them.

use std::collections::{BTreeSet, HashMap, HashSet};

use cprover_bindings::goto_program::{DatatypeComponent, Symbol, Type};
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::targets::TargetData;
use inkwell::types::{
    AnyType, AnyTypeEnum, AsTypeRef, BasicType, BasicTypeEnum, FunctionType, StructType,
};
use inkwell::values::{AsValueRef, BasicValueEnum, FunctionValue, InstructionValue};

use super::Diagnostic;

/// How a memory site depends on a type's LLVM layout.
#[derive(Debug, Clone, Copy)]
pub enum MemoryUse {
    /// A load, store, or atomic, which touches the type's store size.
    Access,
    /// One allocated object, which LLVM sizes by the type's alloc size.
    Object,
    /// Consecutive elements, which LLVM steps by the type's alloc size.
    Stride,
}

#[derive(Debug, Clone)]
enum PointerHint {
    Known(Type),
    Conflict,
}

/// Lowers LLVM types and records any aggregate type symbols they require.
///
/// Pointer lowering is deliberately context-sensitive: other translation stages
/// feed back recovered pointee hints from loads, stores, GEPs, calls, and
/// returns so typed pointers can be reconstructed from opaque LLVM `ptr`
/// values.
#[derive(Debug)]
pub struct TypeLowerer {
    aggregate_symbols: Vec<Symbol>,
    named_structs: BTreeSet<String>,
    /// Tags of structs lowered from packed LLVM structs, whose members may be unaligned.
    packed_structs: BTreeSet<String>,
    /// LLVM structs whose lowered fields do not fit LLVM's field offsets and size.
    misaligned_structs: HashSet<usize>,
    anonymous_structs: HashMap<usize, String>,
    next_anonymous_struct: usize,
    pointer_hints: HashMap<usize, PointerHint>,
    function_return_hints: HashMap<usize, PointerHint>,
    target_data: TargetData,
}

impl Default for TypeLowerer {
    fn default() -> Self {
        Self {
            aggregate_symbols: Vec::new(),
            named_structs: BTreeSet::new(),
            packed_structs: BTreeSet::new(),
            misaligned_structs: HashSet::new(),
            anonymous_structs: HashMap::new(),
            next_anonymous_struct: 0,
            pointer_hints: HashMap::new(),
            function_return_hints: HashMap::new(),
            // An empty layout string is LLVM's default layout.
            target_data: TargetData::create(""),
        }
    }
}

impl TypeLowerer {
    /// Set the module's LLVM data layout, which struct padding and memory layout checks follow.
    pub fn set_target_data(&mut self, data_layout: &str) {
        self.target_data = TargetData::create(data_layout);
    }

    /// The module's data layout.
    pub(super) fn target_data(&self) -> &TargetData {
        &self.target_data
    }

    /// Lower any LLVM type into its GOTO representation.
    pub fn lower_any<'ctx>(
        &mut self,
        typ: AnyTypeEnum<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        match typ {
            AnyTypeEnum::ArrayType(typ) => Ok(self
                .lower_memory(typ.get_element_type(), MemoryUse::Stride)?
                .array_of(typ.len())),
            AnyTypeEnum::FloatType(typ) => self.lower_float(typ.get_bit_width()),
            AnyTypeEnum::FunctionType(typ) => self.lower_function(typ),
            AnyTypeEnum::IntType(typ) => Ok(self.lower_int(typ.get_bit_width())),
            AnyTypeEnum::PointerType(_) => Ok(Type::void_pointer()),
            AnyTypeEnum::StructType(typ) => self.lower_struct(typ),
            AnyTypeEnum::VoidType(_) => Ok(Type::empty()),
            // CBMC vectors only take numeric lanes, so `<N x ptr>` lowers to a pointer array.
            // Arrays are values in GOTO too, and lane access goes through the same indexing.
            AnyTypeEnum::VectorType(typ) => {
                let lane = self.lower_basic(typ.get_element_type())?;
                let len = typ.get_size().into();
                Ok(if lane.is_pointer() {
                    lane.array_of(len)
                } else {
                    Type::vector(lane, len)
                })
            }
            AnyTypeEnum::ScalableVectorType(_) => Err(Diagnostic::unsupported_type(
                "unsupported scalable vector type",
            )),
        }
    }

    /// Lower a basic LLVM type into its GOTO representation.
    pub fn lower_basic<'ctx>(
        &mut self,
        typ: BasicTypeEnum<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        self.lower_any(typ.as_any_type_enum())
    }

    /// Lower one SSA value type, using any recovered pointee information for pointers.
    pub fn lower_value<'ctx>(
        &mut self,
        value: BasicValueEnum<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        self.lower_basic_with_hint(
            value.get_type(),
            self.pointer_pointee(value.as_value_ref() as usize),
        )
    }

    /// Lower one instruction result type, using recovered pointee information for pointers.
    pub fn lower_instruction_result<'ctx>(
        &mut self,
        instruction: InstructionValue<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        self.lower_any_with_hint(
            instruction.get_type(),
            self.pointer_pointee(instruction.as_value_ref() as usize),
        )
    }

    /// Lower a function parameter type, using recovered pointee information for opaque pointers.
    pub fn lower_parameter<'ctx>(
        &mut self,
        value: BasicValueEnum<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        self.lower_value(value)
    }

    /// Lower the `byval(T)` pointee type for parameter `index` of `function`, if present.
    pub fn lower_param_byval<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
        index: u32,
    ) -> std::result::Result<Option<Type>, Diagnostic> {
        let kind = Attribute::get_named_enum_kind_id("byval");
        function
            .get_enum_attribute(AttributeLoc::Param(index), kind)
            .filter(|attr| attr.is_type())
            .map(|attr| self.lower_memory(attr.get_type_value(), MemoryUse::Object))
            .transpose()
    }

    /// Lower a type that lives in memory, failing closed where LLVM lays it out differently.
    pub fn lower_memory<'ctx>(
        &mut self,
        typ: impl AnyType<'ctx>,
        usage: MemoryUse,
    ) -> std::result::Result<Type, Diagnostic> {
        let typ = typ.as_any_type_enum();
        let lowered = self.lower_any(typ)?;
        self.check_memory_layout(typ, usage)?;
        Ok(lowered)
    }

    /// Fail closed when `typ`, already lowered, does not span the bytes LLVM gives it for `usage`.
    ///
    /// `<N x i1>` lowers to N `c_bool` bytes where LLVM packs N bits, so it and any struct
    /// holding it are rejected; `iN` lowers to N bits where LLVM pads it to its alloc size, so it
    /// is rejected as a stride. A single object may be smaller than LLVM's: that only turns an
    /// access to LLVM's trailing padding into a false alarm.
    pub fn check_memory_layout(
        &self,
        typ: AnyTypeEnum<'_>,
        usage: MemoryUse,
    ) -> std::result::Result<(), Diagnostic> {
        let td = &self.target_data;
        let Ok(basic) = BasicTypeEnum::try_from(typ) else {
            return Ok(());
        };
        if let BasicTypeEnum::StructType(s) = basic
            && !s.is_sized()
        {
            if s.is_opaque() && matches!(usage, MemoryUse::Object) {
                return Ok(());
            }
            return Err(Diagnostic::unsupported_type(format!(
                "unsupported unsized struct type {}",
                typ.print_to_string()
            )));
        }
        let lowered = Self::lowered_bit_size(td, basic);
        let fits = !matches!(basic, BasicTypeEnum::StructType(s)
            if self.misaligned_structs.contains(&(s.as_type_ref() as usize)))
            && match usage {
                // CBMC accesses a scalar such as `i2` in whole bytes, as LLVM does.
                MemoryUse::Access => lowered.div_ceil(8) == td.get_store_size(&typ),
                MemoryUse::Object => lowered <= td.get_abi_size(&typ) * 8,
                MemoryUse::Stride => lowered == td.get_abi_size(&typ) * 8,
            };
        if fits {
            Ok(())
        } else {
            Err(Diagnostic::unsupported_type(format!(
                "unsupported memory type {}: LLVM lays it out differently",
                typ.print_to_string()
            )))
        }
    }

    /// Lower a function return type, using recovered pointee information for opaque pointers.
    pub fn lower_function_return<'ctx>(
        &mut self,
        function: FunctionValue<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        function
            .get_type()
            .get_return_type()
            .map_or(Ok(Type::empty()), |typ| {
                self.lower_basic_with_hint(
                    typ,
                    self.function_return_pointee(function.as_value_ref() as usize),
                )
            })
    }

    /// Lower an LLVM function type into a GOTO code type.
    pub fn lower_function<'ctx>(
        &mut self,
        typ: FunctionType<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        let mut params = Vec::with_capacity(typ.count_param_types() as usize);

        for param in typ.get_param_types() {
            let basic: BasicTypeEnum<'ctx> = param
                .try_into()
                .map_err(|_| Diagnostic::unsupported_type("unsupported metadata parameter type"))?;
            params.push(self.lower_basic(basic)?);
        }

        let return_type = typ
            .get_return_type()
            .map_or(Ok(Type::empty()), |typ| self.lower_basic(typ))?;

        if typ.is_var_arg() {
            // `cprover_bindings` already models C-style variadics; keep the named prefix precise
            // and let the call-site checker admit only the extra trailing arguments.
            Ok(Type::variadic_code_with_unnamed_parameters(
                params,
                return_type,
            ))
        } else {
            Ok(Type::code_with_unnamed_parameters(params, return_type))
        }
    }

    /// Return newly discovered aggregate type symbols.
    pub fn take_aggregate_symbols(&mut self) -> Vec<Symbol> {
        std::mem::take(&mut self.aggregate_symbols)
    }

    /// Record a recovered pointee type for one LLVM value.
    pub fn note_pointer_pointee(&mut self, value: usize, pointee: Type) -> bool {
        Self::note_hint(&mut self.pointer_hints, value, pointee)
    }

    /// Copy the hint of value `src`, a conflict included, into value `dst`. Copying only known
    /// pointees would lose a conflict that `src` reaches after `dst` already took its pointee.
    pub(super) fn join_pointer_hint(&mut self, dst: usize, src: usize) -> bool {
        let incoming = self.pointer_hints.get(&src).cloned();
        Self::join_hint(&mut self.pointer_hints, dst, incoming)
    }

    /// [`Self::join_pointer_hint`] from the return hint of `function`.
    pub(super) fn join_pointer_hint_from_return(&mut self, dst: usize, function: usize) -> bool {
        let incoming = self.function_return_hints.get(&function).cloned();
        Self::join_hint(&mut self.pointer_hints, dst, incoming)
    }

    /// [`Self::join_pointer_hint`] into the return hint of `function`.
    pub(super) fn join_function_return_hint(&mut self, function: usize, src: usize) -> bool {
        let incoming = self.pointer_hints.get(&src).cloned();
        Self::join_hint(&mut self.function_return_hints, function, incoming)
    }

    /// Return the recovered pointee type for one LLVM value, if it is not ambiguous.
    pub fn pointer_pointee(&self, value: usize) -> Option<Type> {
        self.pointer_hints.get(&value).and_then(Self::known_hint)
    }

    /// Whether `value` has a hint to propagate: a known pointee or a conflict.
    pub(super) fn has_pointer_hint(&self, value: usize) -> bool {
        self.pointer_hints.contains_key(&value)
    }

    /// Return the recovered pointee type for one function's pointer return, if known.
    pub fn function_return_pointee(&self, function: usize) -> Option<Type> {
        self.function_return_hints
            .get(&function)
            .and_then(Self::known_hint)
    }

    fn lower_float(&self, bits: u32) -> std::result::Result<Type, Diagnostic> {
        match bits {
            16 => Ok(Type::float16()),
            32 => Ok(Type::float()),
            64 => Ok(Type::double()),
            128 => Ok(Type::float128()),
            _ => Err(Diagnostic::unsupported_type(format!(
                "unsupported floating-point width {bits}"
            ))),
        }
    }

    fn lower_int(&self, bits: u32) -> Type {
        if bits == 1 {
            Type::c_bool()
        } else {
            Type::unsigned_int(bits)
        }
    }

    fn lower_any_with_hint<'ctx>(
        &mut self,
        typ: AnyTypeEnum<'ctx>,
        pointer_hint: Option<Type>,
    ) -> std::result::Result<Type, Diagnostic> {
        match typ {
            AnyTypeEnum::PointerType(_) => {
                Ok(pointer_hint.map_or_else(Type::void_pointer, |typ| typ.to_pointer()))
            }
            _ => self.lower_any(typ),
        }
    }

    fn lower_basic_with_hint<'ctx>(
        &mut self,
        typ: BasicTypeEnum<'ctx>,
        pointer_hint: Option<Type>,
    ) -> std::result::Result<Type, Diagnostic> {
        self.lower_any_with_hint(typ.as_any_type_enum(), pointer_hint)
    }

    fn lower_struct<'ctx>(
        &mut self,
        typ: StructType<'ctx>,
    ) -> std::result::Result<Type, Diagnostic> {
        if typ.is_opaque() {
            let tag = typ
                .get_name()
                .and_then(|name| name.to_str().ok())
                .ok_or_else(|| Diagnostic::unsupported_type("unsupported anonymous opaque struct"))?
                .to_owned();
            // Emit an incomplete struct so CBMC can link a defining TU against this declaration
            // while still rejecting dereferences in isolation.
            if self.named_structs.insert(tag.clone()) {
                self.aggregate_symbols
                    .push(Symbol::incomplete_struct(tag.clone(), tag.clone()));
            }
            return Ok(Type::struct_tag(tag));
        }
        if !typ.is_sized() {
            return Err(Diagnostic::unsupported_type(format!(
                "unsupported unsized struct type {}",
                typ.print_to_string()
            )));
        }
        // Lower each LLVM field to its GOTO type first so we can query
        // target_data for field offsets and sizes without borrow conflicts.
        let field_types = typ.get_field_types();
        let goto_fields: Vec<Type> = field_types
            .iter()
            .map(|&f| self.lower_basic(f))
            .collect::<std::result::Result<Vec<_>, _>>()?;

        // Build components, inserting explicit padding wherever the data layout
        // leaves a gap between consecutive fields (and after the last field).
        // Without explicit padding CBMC's static sizeof sums field widths with
        // no alignment gaps, producing a value smaller than the real struct
        // size; its bounds checker then statically proves byte-offset accesses
        // are out-of-range and emits `ASSERT false`.
        let nfields = field_types.len();
        let mut components: Vec<DatatypeComponent> = Vec::new();
        let mut pad_counter: usize = 0;
        let mut misaligned = false;

        let td = &self.target_data;
        // Track the cursor in bits and advance by the lowered GOTO field's
        // actual bit span rather than LLVM's ABI size: non-ABI-sized integers
        // like `i24` lower to a 24-bit bitvector in CBMC even though LLVM's
        // `get_abi_size` reports 4 bytes, so advancing by ABI size would omit
        // the trailing padding CBMC needs to match LLVM's allocation size.
        let mut cursor_bits: u64 = 0;
        for i in 0..nfields {
            let field_offset_bits = td
                .offset_of_element(&typ, i as u32)
                .map_or(cursor_bits, |off| off * 8);
            // A lowered field larger than its LLVM slot cannot match LLVM's layout. The
            // struct is still fine as an SSA value, so only memory uses reject it.
            misaligned |= field_offset_bits < cursor_bits
                || self
                    .check_memory_layout(field_types[i].as_any_type_enum(), MemoryUse::Object)
                    .is_err();
            // Insert padding between cursor and this field's actual start.
            if field_offset_bits > cursor_bits {
                components.push(DatatypeComponent::padding(
                    format!("$pad{pad_counter}"),
                    field_offset_bits - cursor_bits,
                ));
                pad_counter += 1;
            }
            components.push(DatatypeComponent::field(
                format!("field{i}"),
                goto_fields[i].clone(),
            ));
            cursor_bits = field_offset_bits + Self::lowered_bit_size(td, field_types[i]);
        }
        // Trailing padding to reach the struct's total ABI size.
        let struct_bits = td.get_abi_size(&typ) * 8;
        misaligned |= struct_bits < cursor_bits;
        if struct_bits > cursor_bits {
            components.push(DatatypeComponent::padding(
                format!("$pad{pad_counter}"),
                struct_bits - cursor_bits,
            ));
        }
        if misaligned {
            self.misaligned_structs.insert(typ.as_type_ref() as usize);
        }

        let tag = match typ.get_name().and_then(|name| name.to_str().ok()) {
            Some(name) => {
                let tag = name.to_owned();
                if self.named_structs.insert(tag.clone()) {
                    self.aggregate_symbols.push(Symbol::struct_type(
                        tag.clone(),
                        tag.clone().into(),
                        components.clone(),
                    ));
                }
                tag
            }
            None => {
                let key = typ.as_type_ref() as usize;
                // Anonymous LLVM structs still need stable tags on the GOTO side so later
                // lookups (for example `cmpxchg` result reconstruction) see one type.
                if let Some(tag) = self.anonymous_structs.get(&key) {
                    return Ok(Type::struct_tag(tag.clone()));
                }

                let tag = format!("anon.struct.{}", self.next_anonymous_struct);
                self.next_anonymous_struct += 1;
                self.anonymous_structs.insert(key, tag.clone());
                self.aggregate_symbols.push(Symbol::struct_type(
                    tag.clone(),
                    tag.clone().into(),
                    components,
                ));
                tag
            }
        };

        let typ_out = Type::struct_tag(tag);
        if typ.is_packed()
            && let Some(tag) = typ_out.tag()
        {
            self.packed_structs.insert(tag.to_string());
        }
        Ok(typ_out)
    }

    /// Whether `typ` is a struct lowered from a packed LLVM struct, whose members may be unaligned.
    pub fn is_packed_struct(&self, typ: &Type) -> bool {
        typ.tag()
            .is_some_and(|tag| self.packed_structs.contains(&tag.to_string()))
    }

    /// Return the bit width that CBMC's `sizeof` sums for `typ` after lowering.
    fn lowered_bit_size(td: &TargetData, typ: BasicTypeEnum<'_>) -> u64 {
        match typ {
            BasicTypeEnum::ArrayType(typ) => {
                u64::from(typ.len()) * Self::lowered_bit_size(td, typ.get_element_type())
            }
            BasicTypeEnum::FloatType(typ) => u64::from(typ.get_bit_width()),
            // `i1` lowers to 8-bit `c_bool`; all other `iN` lower to `unsignedbv[N]`.
            BasicTypeEnum::IntType(typ) => {
                let bits = typ.get_bit_width();
                if bits == 1 { 8 } else { u64::from(bits) }
            }
            // `lower_struct` pads nested structs to their LLVM ABI size.
            BasicTypeEnum::PointerType(_) | BasicTypeEnum::StructType(_) => {
                td.get_abi_size(&typ) * 8
            }
            BasicTypeEnum::VectorType(typ) => {
                u64::from(typ.get_size()) * Self::lowered_bit_size(td, typ.get_element_type())
            }
            BasicTypeEnum::ScalableVectorType(_) => {
                unreachable!("scalable vectors are rejected before struct layout")
            }
        }
    }

    fn note_hint(hints: &mut HashMap<usize, PointerHint>, key: usize, pointee: Type) -> bool {
        match hints.get_mut(&key) {
            None => {
                hints.insert(key, PointerHint::Known(pointee));
                true
            }
            Some(PointerHint::Known(existing)) if *existing == pointee => false,
            Some(PointerHint::Conflict) => false,
            Some(slot) => {
                // Conflicting recovery sites fall back to `void *` by marking the hint
                // ambiguous instead of picking one arbitrary pointee type.
                *slot = PointerHint::Conflict;
                true
            }
        }
    }

    fn join_hint(
        hints: &mut HashMap<usize, PointerHint>,
        key: usize,
        incoming: Option<PointerHint>,
    ) -> bool {
        match incoming {
            None => false,
            Some(PointerHint::Known(pointee)) => Self::note_hint(hints, key, pointee),
            Some(PointerHint::Conflict) => !matches!(
                hints.insert(key, PointerHint::Conflict),
                Some(PointerHint::Conflict)
            ),
        }
    }

    fn known_hint(hint: &PointerHint) -> Option<Type> {
        match hint {
            PointerHint::Known(typ) => Some(typ.clone()),
            PointerHint::Conflict => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkwell::context::Context;
    use inkwell::types::AnyType;
    use inkwell::values::BasicValue;

    #[test]
    fn lowers_i32_to_unsigned_bv() {
        let context = Context::create();
        let lowered = TypeLowerer::default()
            .lower_any(context.i32_type().as_any_type_enum())
            .expect("failed to lower i32");

        assert_eq!(lowered, Type::unsigned_int(32_u32));
    }

    #[test]
    fn lowers_function_types() {
        let context = Context::create();
        let fn_type = context
            .void_type()
            .fn_type(&[context.i32_type().into()], false);
        let lowered = TypeLowerer::default()
            .lower_function(fn_type)
            .expect("failed to lower function");

        assert!(lowered.is_code());
    }

    #[test]
    fn lowers_pointer_values_with_recovered_pointees() {
        let context = Context::create();
        let module = context.create_module("ptr");
        let function = module.add_function(
            "f",
            context
                .ptr_type(inkwell::AddressSpace::default())
                .fn_type(&[], false),
            None,
        );
        let block = context.append_basic_block(function, "entry");
        let builder = context.create_builder();
        builder.position_at_end(block);
        let ptr = builder
            .build_alloca(context.i32_type(), "ptr")
            .expect("alloca should build");

        let mut lowerer = TypeLowerer::default();
        lowerer.note_pointer_pointee(ptr.as_value_ref() as usize, Type::unsigned_int(32_u32));
        let lowered = lowerer
            .lower_value(ptr.as_basic_value_enum())
            .expect("pointer should lower");

        assert_eq!(lowered, Type::unsigned_int(32_u32).to_pointer());
    }

    #[test]
    fn pads_non_abi_sized_integer_struct_field_to_alloc_size() {
        let context = Context::create();
        let i24 = context
            .custom_width_int_type(std::num::NonZeroU32::new(24).unwrap())
            .expect("i24 should construct");
        let struct_type = context.opaque_struct_type("union.U");
        struct_type.set_body(&[i24.into()], false);

        let mut lowerer = TypeLowerer::default();
        lowerer.set_target_data(
            "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128",
        );
        let lowered = lowerer
            .lower_any(struct_type.as_any_type_enum())
            .expect("struct should lower");
        assert_eq!(lowered, Type::struct_tag("union.U"));

        let symbols = lowerer.take_aggregate_symbols();
        assert_eq!(symbols.len(), 1);
        assert_eq!(
            symbols[0].typ.components(),
            Some(&vec![
                DatatypeComponent::field("field0", Type::unsigned_int(24_u32)),
                DatatypeComponent::padding("$pad0", 8),
            ])
        );
    }

    #[test]
    fn lowers_opaque_struct_as_incomplete_object() {
        let context = Context::create();
        let opaque = context.opaque_struct_type("struct.fwd");
        let wrapper = context.opaque_struct_type("struct.wrap");
        wrapper.set_body(&[context.i32_type().into(), opaque.into()], false);

        let mut lowerer = TypeLowerer::default();
        lowerer.set_target_data(
            "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128",
        );
        let lowered = lowerer
            .lower_memory(opaque.as_any_type_enum(), MemoryUse::Object)
            .expect("opaque struct object should lower");
        assert_eq!(lowered, Type::struct_tag("struct.fwd"));

        let symbols = lowerer.take_aggregate_symbols();
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].typ, Type::incomplete_struct("struct.fwd"));

        assert!(
            lowerer
                .lower_memory(opaque.as_any_type_enum(), MemoryUse::Access)
                .is_err()
        );
        assert!(
            lowerer
                .lower_memory(opaque.as_any_type_enum(), MemoryUse::Stride)
                .is_err()
        );
        assert!(
            lowerer
                .lower_memory(wrapper.as_any_type_enum(), MemoryUse::Object)
                .is_err()
        );
    }
}
