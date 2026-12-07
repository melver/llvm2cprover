; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "A definition in the reserved __CPROVER_ namespace fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

define void @__CPROVER_assume(i1 %cond) {
entry:
  ret void
}

define i32 @main() {
entry:
  call void @__CPROVER_assume(i1 false)
  ret i32 0
}
