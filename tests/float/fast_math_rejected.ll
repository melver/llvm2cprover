; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "fast-math flags make some results poison, so they fail closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

define i32 @main() {
  %nan = fdiv double 0.000000e+00, 0.000000e+00
  %eq = fcmp nnan oeq double %nan, %nan
  %r = zext i1 %eq to i32
  ret i32 %r
}
