; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an alias named like the synthesized constructor function fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @init, ptr null }]
@__llvm2cprover_global_ctors = alias void (), ptr @init

define internal void @init() {
  ret void
}

define i32 @main() {
  ret i32 0
}
