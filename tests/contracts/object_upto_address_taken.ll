; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "taking the address of __llvm2cprover_object_upto fails closed"
; ---

@fp = global ptr @__llvm2cprover_object_upto

declare ptr @__llvm2cprover_object_upto(ptr, i64)

define i32 @target(ptr %p) {
entry:
  ret i32 0
}

define ptr @assigns_target(ptr %p) {
entry:
  %frame = call ptr @__llvm2cprover_object_upto(ptr %p, i64 4)
  ret ptr %frame
}
