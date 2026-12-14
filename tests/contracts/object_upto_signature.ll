; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "a __llvm2cprover_object_upto declaration without a size parameter fails closed"
; ---

declare ptr @__llvm2cprover_object_upto(ptr)

define i32 @target(ptr %p) {
entry:
  ret i32 0
}

define ptr @assigns_target(ptr %p) {
entry:
  %frame = call ptr @__llvm2cprover_object_upto(ptr %p)
  ret ptr %frame
}
