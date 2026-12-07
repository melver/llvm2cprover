; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "--unsound=fast-math verifies the IEEE result of fast-math operations"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--unsound=fast-math"]
; ---

declare void @__CPROVER_assert(i1, ptr)

@.msg = private unnamed_addr constant [13 x i8] c"ieee nan sum\00"

define i32 @main() {
  %nan = fdiv double 0.000000e+00, 0.000000e+00
  %sum = fadd fast double %nan, 1.000000e+00
  %uno = fcmp nnan uno double %sum, %sum
  call void @__CPROVER_assert(i1 %uno, ptr @.msg)
  ret i32 0
}
