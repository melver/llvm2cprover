; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an .init_array declaration without an initializer fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@init = external global ptr, section ".init_array"

define i32 @main() {
  ret i32 0
}
