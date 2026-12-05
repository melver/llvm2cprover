; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "CBMC float classification builtins lower to their predicates"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare i1 @__CPROVER_isnanf(float)
declare i1 @__CPROVER_isnand(double)
declare i1 @__CPROVER_isinff(float)
declare i1 @__CPROVER_isinfd(double)
declare i1 @__CPROVER_isfinitef(float)
declare i32 @__CPROVER_isfinited(double)
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
  %nan = call i1 @__CPROVER_isnanf(float 0x7FF8000000000000)
  call void @__CPROVER_assert(i1 %nan, ptr null)
  %inf = call i1 @__CPROVER_isinfd(double 0xFFF0000000000000)
  call void @__CPROVER_assert(i1 %inf, ptr null)
  %fin = call i1 @__CPROVER_isfinitef(float 1.0)
  call void @__CPROVER_assert(i1 %fin, ptr null)
  %notnan = call i1 @__CPROVER_isnand(double 1.0)
  %ok2 = xor i1 %notnan, true
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  %notinf = call i1 @__CPROVER_isinff(float 0x7FF8000000000000)
  %ok3 = xor i1 %notinf, true
  call void @__CPROVER_assert(i1 %ok3, ptr null)
  %notfin = call i32 @__CPROVER_isfinited(double 0x7FF0000000000000)
  %ok = icmp eq i32 %notfin, 0
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
