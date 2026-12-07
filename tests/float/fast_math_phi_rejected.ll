; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "fast-math flags on a phi fail closed like on any other instruction"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

define i32 @main() {
entry:
  br label %next

next:
  %x = phi nnan double [ 0.000000e+00, %entry ]
  %r = fptosi double %x to i32
  ret i32 %r
}
