; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.sqrt fails closed when the module defines sqrt, which CBMC's model would bypass"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

declare double @llvm.sqrt.f64(double)

define double @sqrt(double %x) {
entry:
  ret double 0.0
}

define i32 @main() {
entry:
  %r = call double @llvm.sqrt.f64(double 4.0)
  ret i32 0
}
