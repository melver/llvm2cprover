; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "assigns helpers reject local stack frames reloaded from a spill slot"
; ---

define i32 @target() {
entry:
  ret i32 0
}

define ptr @assigns_target() {
entry:
  %slot = alloca ptr
  %local = alloca i32
  store ptr %local, ptr %slot
  %reloaded = load ptr, ptr %slot
  %derived = getelementptr i32, ptr %reloaded, i64 0
  ret ptr %derived
}
