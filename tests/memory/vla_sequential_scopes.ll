; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "sequential VLA scopes each free only their own VLA"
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
  %sp1 = call ptr @llvm.stacksave()
  %a = alloca i32, i64 %n, align 4
  store i32 1, ptr %a, align 4
  call void @llvm.stackrestore(ptr %sp1)
  %sp2 = call ptr @llvm.stacksave()
  %b = alloca i32, i64 %n, align 4
  store i32 2, ptr %b, align 4
  %v = load i32, ptr %b, align 4
  call void @llvm.stackrestore(ptr %sp2)
  ret i32 %v
}
