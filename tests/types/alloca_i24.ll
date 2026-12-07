; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a single i24 alloca is accepted: the lowered 3-byte object is smaller than LLVM's 4 bytes but holds every i24 access"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %p = alloca i24, align 4
  store i24 -2, ptr %p
  %v = load i24, ptr %p
  %ok = icmp eq i24 %v, 16777214
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
