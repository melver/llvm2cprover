; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an .init_array global inside an unnamed constant array that code uses fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@init = internal global ptr @f, section ".init_array"
@llvm.used = appending global [1 x ptr] [ptr @init], section "llvm.metadata"

define internal void @f() {
  ret void
}

define i32 @main() {
  %p = alloca [1 x ptr]
  store [1 x ptr] [ptr @init], ptr %p
  ret i32 0
}
