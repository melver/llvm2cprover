; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a load through a negative constant GEP before the object is out of bounds"
; expected = "VERIFICATION FAILED"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@a = global [3 x i32] [i32 10, i32 20, i32 30]

define i32 @main() {
entry:
  %v = load i32, ptr getelementptr inbounds (i8, ptr @a, i64 -4)
  ret i32 %v
}
