; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an llvm.global_ctors entry with a priority other than i32 fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@llvm.global_ctors = appending global [1 x { i128, ptr, ptr }] [{ i128, ptr, ptr } { i128 65535, ptr @init, ptr null }]

define internal void @init() {
  ret void
}

define i32 @main() {
  ret i32 0
}
