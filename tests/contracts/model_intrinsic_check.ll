; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a manifest model pins a check-selection intrinsic that otherwise returns either value"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare i1 @llvm.allow.ubsan.check(i8)

define i1 @model_ubsan_check(i8 %kind) {
entry:
  ret i1 true
}

define i32 @main() {
entry:
  %check = call i1 @llvm.allow.ubsan.check(i8 3)
  call void @__CPROVER_assert(i1 %check, ptr null)
  ret i32 0
}
