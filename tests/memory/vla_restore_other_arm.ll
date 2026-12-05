; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a restore on one arm does not need the VLA allocated on the other"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "test"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i1 @__CPROVER_nondet_bool()
declare void @__CPROVER_assume(i1)

define i32 @test(i64 %n) {
entry:
  %ok = icmp ult i64 %n, 16
  call void @__CPROVER_assume(i1 %ok)
  %pos = icmp ugt i64 %n, 0
  call void @__CPROVER_assume(i1 %pos)
  %sp = call ptr @llvm.stacksave()
  %c = call i1 @__CPROVER_nondet_bool()
  br i1 %c, label %allocate, label %restore

restore:
  call void @llvm.stackrestore(ptr %sp)
  ret i32 0

allocate:
  %a = alloca i32, i64 %n, align 4
  store i32 1, ptr %a, align 4
  ret i32 1
}
