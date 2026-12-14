; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "__llvm2cprover_object_upto with a non-constant size fails closed"
; ---

declare ptr @__llvm2cprover_object_upto(ptr, i64)

define i32 @target(ptr %p, i64 %n) {
entry:
  ret i32 0
}

define ptr @assigns_target(ptr %p, i64 %n) {
entry:
  %frame = call ptr @__llvm2cprover_object_upto(ptr %p, i64 %n)
  ; Without the size check, this load would give the frame an `i32` pointee and translation
  ; would succeed with a 4-byte frame.
  %unused = load i32, ptr %frame
  ret ptr %frame
}
