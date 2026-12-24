; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Pointer recovery handles loads from null under null_pointer_is_valid"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

define i32 @main() null_pointer_is_valid {
entry:
  %p = load ptr, ptr null, align 8
  %v = load i32, ptr %p, align 4
  ret i32 %v
}
