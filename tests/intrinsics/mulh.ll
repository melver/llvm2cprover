; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.umulh and llvm.smulh compute high-half products for scalars and vectors"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare i8 @__CPROVER_nondet_uchar()
declare i8 @llvm.umulh.i8(i8, i8)
declare i8 @llvm.smulh.i8(i8, i8)
declare i64 @llvm.umulh.i64(i64, i64)
declare i64 @llvm.smulh.i64(i64, i64)
declare i24 @llvm.umulh.i24(i24, i24)
declare i24 @llvm.smulh.i24(i24, i24)
declare i128 @llvm.umulh.i128(i128, i128)
declare i1 @llvm.umulh.i1(i1, i1)
declare i1 @llvm.smulh.i1(i1, i1)
declare <2 x i32> @llvm.umulh.v2i32(<2 x i32>, <2 x i32>)
declare <2 x i32> @llvm.smulh.v2i32(<2 x i32>, <2 x i32>)

define i32 @main() {
entry:
  ; (2^64 - 1) * (2^64 - 1) = (2^64 - 2) * 2^64 + 1
  %u64 = call i64 @llvm.umulh.i64(i64 -1, i64 -1)
  %u64_ok = icmp eq i64 %u64, -2
  call void @__CPROVER_assert(i1 %u64_ok, ptr null)

  ; (-2^63) * (-2^63) = 2^126 -> high 64 bits = 2^62 = 4611686018427387904
  %s64_min = call i64 @llvm.smulh.i64(i64 -9223372036854775808, i64 -9223372036854775808)
  %s64_min_ok = icmp eq i64 %s64_min, 4611686018427387904
  call void @__CPROVER_assert(i1 %s64_min_ok, ptr null)

  ; (-1) * 1 = -1 -> arithmetic high 64 bits = -1
  %s64_neg = call i64 @llvm.smulh.i64(i64 -1, i64 1)
  %s64_neg_ok = icmp eq i64 %s64_neg, -1
  call void @__CPROVER_assert(i1 %s64_neg_ok, ptr null)

  ; Odd width i24 and wide i128
  %u24 = call i24 @llvm.umulh.i24(i24 -1, i24 -1)
  %u24_ok = icmp eq i24 %u24, 16777214
  call void @__CPROVER_assert(i1 %u24_ok, ptr null)
  %s24 = call i24 @llvm.smulh.i24(i24 -8388608, i24 -8388608)
  %s24_ok = icmp eq i24 %s24, 4194304
  call void @__CPROVER_assert(i1 %s24_ok, ptr null)
  %u128 = call i128 @llvm.umulh.i128(i128 -1, i128 -1)
  %u128_ok = icmp eq i128 %u128, -2
  call void @__CPROVER_assert(i1 %u128_ok, ptr null)

  ; Symbolic equivalence over all i8 operand pairs
  %x = call i8 @__CPROVER_nondet_uchar()
  %y = call i8 @__CPROVER_nondet_uchar()
  %u8 = call i8 @llvm.umulh.i8(i8 %x, i8 %y)
  %xu16 = zext i8 %x to i16
  %yu16 = zext i8 %y to i16
  %pu16 = mul i16 %xu16, %yu16
  %su16 = lshr i16 %pu16, 8
  %ref_u8 = trunc i16 %su16 to i8
  %u8_ok = icmp eq i8 %u8, %ref_u8
  call void @__CPROVER_assert(i1 %u8_ok, ptr null)

  %s8 = call i8 @llvm.smulh.i8(i8 %x, i8 %y)
  %xs16 = sext i8 %x to i16
  %ys16 = sext i8 %y to i16
  %ps16 = mul i16 %xs16, %ys16
  %ss16 = ashr i16 %ps16, 8
  %ref_s8 = trunc i16 %ss16 to i8
  %s8_ok = icmp eq i8 %s8, %ref_s8
  call void @__CPROVER_assert(i1 %s8_ok, ptr null)

  ; 1-bit edge cases
  %u1 = call i1 @llvm.umulh.i1(i1 true, i1 true)
  %u1_ok = icmp eq i1 %u1, false
  call void @__CPROVER_assert(i1 %u1_ok, ptr null)
  %s1 = call i1 @llvm.smulh.i1(i1 true, i1 true)
  %s1_ok = icmp eq i1 %s1, false
  call void @__CPROVER_assert(i1 %s1_ok, ptr null)

  ; Vectors
  %vu = call <2 x i32> @llvm.umulh.v2i32(<2 x i32> <i32 -1, i32 65536>, <2 x i32> <i32 2, i32 65536>)
  %vu0 = extractelement <2 x i32> %vu, i32 0
  %vu1 = extractelement <2 x i32> %vu, i32 1
  %vu0_ok = icmp eq i32 %vu0, 1
  %vu1_ok = icmp eq i32 %vu1, 1
  call void @__CPROVER_assert(i1 %vu0_ok, ptr null)
  call void @__CPROVER_assert(i1 %vu1_ok, ptr null)

  %vs = call <2 x i32> @llvm.smulh.v2i32(<2 x i32> <i32 -1, i32 -2147483648>, <2 x i32> <i32 1, i32 -2147483648>)
  %vs0 = extractelement <2 x i32> %vs, i32 0
  %vs1 = extractelement <2 x i32> %vs, i32 1
  %vs0_ok = icmp eq i32 %vs0, -1
  %vs1_ok = icmp eq i32 %vs1, 1073741824
  call void @__CPROVER_assert(i1 %vs0_ok, ptr null)
  call void @__CPROVER_assert(i1 %vs1_ok, ptr null)

  ret i32 0
}
