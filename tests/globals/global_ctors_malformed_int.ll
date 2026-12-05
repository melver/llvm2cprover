; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an llvm.global_ctors entry with an integer in place of the function pointer fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@llvm.global_ctors = appending global [1 x { i32, i32, ptr }] [{ i32, i32, ptr } { i32 65535, i32 0, ptr null }]

define internal void @init() {
  ret void
}

define i32 @main() {
  ret i32 0
}
