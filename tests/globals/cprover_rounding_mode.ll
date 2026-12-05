; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a declaration of a CBMC-predeclared global reuses CBMC's symbol"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; The symbol table already holds CBMC's `__CPROVER_rounding_mode`; inserting
; LLVM's declaration again used to panic.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@__CPROVER_rounding_mode = external global i32

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
  store i32 3, ptr @__CPROVER_rounding_mode
  %mode = load i32, ptr @__CPROVER_rounding_mode
  %ok = icmp eq i32 %mode, 3
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
