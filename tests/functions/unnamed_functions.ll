; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "unnamed functions stay distinct symbols"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define internal i32 @0() {
  ret i32 1
}

define internal i32 @1() {
  ret i32 2
}

define i32 @main() {
  %a = call i32 @0()
  %b = call i32 @1()
  %sum = add i32 %a, %b
  %ok = icmp eq i32 %sum, 3
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
