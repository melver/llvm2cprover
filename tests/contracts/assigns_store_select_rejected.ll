; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "assigns helpers reject stores that may write nonlocal state"
; ---

define i32 @target(ptr %p, i1 %c) {
entry:
  ret i32 0
}

define ptr @assigns_target(ptr %p, i1 %c) {
entry:
  %local = alloca i32
  %destination = select i1 %c, ptr %local, ptr %p
  store i32 0, ptr %destination
  %derived = getelementptr i32, ptr %p, i64 0
  ret ptr %derived
}
