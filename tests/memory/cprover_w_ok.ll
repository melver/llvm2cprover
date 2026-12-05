; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "__CPROVER_w_ok and __CPROVER_rw_ok lower like __CPROVER_r_ok"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; CBMC checks all three identically (goto_check_c's r_or_w_ok).

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@a = global [4 x i32] zeroinitializer

declare i1 @__CPROVER_w_ok(ptr, i64)
declare i1 @__CPROVER_rw_ok(ptr, i64)
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
  %w = call i1 @__CPROVER_w_ok(ptr @a, i64 16)
  call void @__CPROVER_assert(i1 %w, ptr null)
  %rw = call i1 @__CPROVER_rw_ok(ptr @a, i64 16)
  call void @__CPROVER_assert(i1 %rw, ptr null)
  %past = getelementptr i8, ptr @a, i64 4
  %w2 = call i1 @__CPROVER_w_ok(ptr %past, i64 16)
  %nw2 = xor i1 %w2, true
  call void @__CPROVER_assert(i1 %nw2, ptr null)
  ret i32 0
}
