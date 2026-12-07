; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "A call or invoke of a module's own __assert_fail runs its body instead of the failure hook"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

declare void @__CPROVER_assert(i1, ptr)
declare i32 @__gxx_personality_v0(...)

@msg = private constant [6 x i8] c"x > 0\00"
@ran = global i32 0

define void @__assert_fail(ptr %a, ptr %f, i32 %l, ptr %fn) {
entry:
  %ran = load i32, ptr @ran
  %next = add i32 %ran, 1
  store i32 %next, ptr @ran
  ret void
}

define i32 @main() personality ptr @__gxx_personality_v0 {
entry:
  call void @__assert_fail(ptr @msg, ptr @msg, i32 1, ptr @msg)
  %ran1 = load i32, ptr @ran
  %ok1 = icmp eq i32 %ran1, 1
  call void @__CPROVER_assert(i1 %ok1, ptr null)
  invoke void @__assert_fail(ptr @msg, ptr @msg, i32 1, ptr @msg)
          to label %normal unwind label %cleanup
normal:
  %ran2 = load i32, ptr @ran
  %ok2 = icmp eq i32 %ran2, 2
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  ret i32 0
cleanup:
  %landing = landingpad { ptr, i32 } cleanup
  ret i32 0
}
