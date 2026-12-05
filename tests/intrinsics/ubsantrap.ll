; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.ubsantrap is an assertion failure"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @llvm.ubsantrap(i8 immarg)

define i32 @main() {
  call void @llvm.ubsantrap(i8 0)
  ret i32 0
}
