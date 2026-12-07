; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "--rename-prefix keeps running a module's own __assert_fail"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "v1_main"
; translator_flags = ["--rename-prefix", "v1_"]
; ---

declare void @__CPROVER_assert(i1, ptr)

@msg = private constant [6 x i8] c"x > 0\00"
@ran = global i32 0

define void @__assert_fail(ptr %a, ptr %f, i32 %l, ptr %fn) {
entry:
  store i32 1, ptr @ran
  ret void
}

define i32 @main() {
entry:
  call void @__assert_fail(ptr @msg, ptr @msg, i32 1, ptr @msg)
  %ran = load i32, ptr @ran
  %ok = icmp eq i32 %ran, 1
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
