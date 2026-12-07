; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "A definition of a modeled C runtime function with another signature fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

define i32 @unlink(ptr %path, i32 %flags) {
entry:
  ret i32 42
}

define i32 @main() {
entry:
  %r = call i32 @unlink(ptr null, i32 0)
  ret i32 %r
}
