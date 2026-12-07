; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an .init_array entry used by code fails closed: the loader reads it, not the module"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@init = internal global ptr @f, section ".init_array"
@llvm.used = appending global [1 x ptr] [ptr @init], section "llvm.metadata"

define internal void @f() {
  ret void
}

define internal void @g() {
  ret void
}

define i32 @main() {
  store ptr @g, ptr @init
  ret i32 0
}
