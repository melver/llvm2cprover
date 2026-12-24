; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Dereferencing an external global of opaque struct type fails bounds checks"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

%struct.fwd = type opaque
@ext_obj = external global %struct.fwd

define i32 @main() {
entry:
  %v = load i32, ptr @ext_obj, align 4
  ret i32 %v
}
