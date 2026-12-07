; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a definition of the reserved constructor function fails closed under --rename-prefix"
; expected = "TRANSLATION FAILED"
; entry = "p_main"
; translator_flags = ["--rename-prefix", "p_"]
; ---

define void @__llvm2cprover_global_ctors() {
  ret void
}

define i32 @main() {
  call void @__llvm2cprover_global_ctors()
  ret i32 0
}
