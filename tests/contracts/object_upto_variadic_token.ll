; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "a token passed to __llvm2cprover_object_upto as a variadic argument fails closed"
; ---

declare ptr @__llvm2cprover_object_upto(ptr, i64)

define ptr @f(ptr %p) {
entry:
  %r = call ptr (ptr, ...) @__llvm2cprover_object_upto(ptr %p, token none)
  ret ptr %r
}
