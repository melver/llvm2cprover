; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "ptrtoaddr yields the address bits that ptrtoint does, as instruction and constant"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

@value = global i32 9
@addr = global i64 ptrtoaddr (ptr @value to i64)

define i32 @main() {
entry:
  %int = ptrtoint ptr @value to i64
  %addr = ptrtoaddr ptr @value to i64
  %same = icmp eq i64 %addr, %int
  call void @__CPROVER_assert(i1 %same, ptr null)

  %global = load i64, ptr @addr
  %global_same = icmp eq i64 %global, %int
  call void @__CPROVER_assert(i1 %global_same, ptr null)

  %operand_same = icmp eq i64 ptrtoaddr (ptr @value to i64), %int
  call void @__CPROVER_assert(i1 %operand_same, ptr null)

  %v0 = insertelement <2 x ptr> poison, ptr @value, i32 0
  %v = insertelement <2 x ptr> %v0, ptr null, i32 1
  %lanes = ptrtoaddr <2 x ptr> %v to <2 x i64>
  %lane0 = extractelement <2 x i64> %lanes, i32 0
  %lane1 = extractelement <2 x i64> %lanes, i32 1
  %lane0_same = icmp eq i64 %lane0, %int
  call void @__CPROVER_assert(i1 %lane0_same, ptr null)
  %lane1_null = icmp eq i64 %lane1, 0
  call void @__CPROVER_assert(i1 %lane1_null, ptr null)
  ret i32 0
}
