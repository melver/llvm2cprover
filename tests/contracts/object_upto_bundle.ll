; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "operand-bundle inputs do not stand in for __llvm2cprover_object_upto's arguments"
; ---

declare ptr @__llvm2cprover_object_upto()

define i32 @target(ptr %p) {
entry:
  ret i32 0
}

define ptr @assigns_target(ptr %p) {
entry:
  %frame = call ptr @__llvm2cprover_object_upto() [ "a"(ptr %p), "b"(i64 4) ]
  ret ptr %frame
}
