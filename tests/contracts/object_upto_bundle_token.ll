; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "a token operand-bundle input where __llvm2cprover_object_upto's size would be fails closed"
; ---

declare token @llvm.coro.id(i32, ptr, ptr, ptr)
declare ptr @__llvm2cprover_object_upto()

define ptr @f(ptr %p) {
entry:
  %t = call token @llvm.coro.id(i32 0, ptr null, ptr null, ptr null)
  %r = call ptr @__llvm2cprover_object_upto() [ "a"(ptr %p), "b"(token %t) ]
  ret ptr %r
}
