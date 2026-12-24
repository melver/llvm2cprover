; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Modeling an intrinsic with a metadata parameter fails closed with a diagnostic"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare i64 @llvm.read_register.i64(metadata)

!0 = !{!"rsp"}

define i64 @read_sp_model() {
entry:
  ret i64 0
}

define i64 @main() {
entry:
  %v = call i64 @llvm.read_register.i64(metadata !0)
  ret i64 %v
}
