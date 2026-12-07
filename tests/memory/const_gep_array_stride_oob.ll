; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a leading constant GEP index over the whole array type steps past the object"
; expected = "VERIFICATION FAILED"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@a = global [4 x i32] [i32 1, i32 2, i32 3, i32 4]

define i32 @main() {
entry:
  %v = load i32, ptr getelementptr ([4 x i32], ptr @a, i64 1)
  ret i32 %v
}
