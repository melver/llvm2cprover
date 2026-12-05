; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "unnamed globals stay distinct symbols"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; UBSan emits its type descriptors as `@0`, `@1`, ...; all would map to the
; empty symbol name.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@0 = private global i32 1
@1 = private global i32 2

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
  %a = load i32, ptr @0
  %b = load i32, ptr @1
  %sum = add i32 %a, %b
  %ok = icmp eq i32 %sum, 3
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
