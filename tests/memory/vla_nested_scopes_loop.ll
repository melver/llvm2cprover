; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an inner VLA scope in a loop does not free the outer VLA"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "test"
; esbmc_skip = "ESBMC gives a wrong verdict on the VLA bound"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i1 @__CPROVER_nondet_bool()
declare void @__CPROVER_assume(i1)

define internal void @write(ptr %p) {
  store i32 1, ptr %p, align 4
  ret void
}

define i32 @test(i64 %n) {
entry:
  %ok = icmp ult i64 %n, 16
  call void @__CPROVER_assume(i1 %ok)
  %pos = icmp ugt i64 %n, 0
  call void @__CPROVER_assume(i1 %pos)
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %i.next, %loop ]
  %sp1 = call ptr @llvm.stacksave()
  %a = alloca i32, i64 %n, align 4
  %sp2 = call ptr @llvm.stacksave()
  %b = alloca i32, i64 %n, align 4
  call void @llvm.stackrestore(ptr %sp2)
  call void @write(ptr %a)
  call void @llvm.stackrestore(ptr %sp1)
  %i.next = add i32 %i, 1
  %more = icmp ult i32 %i.next, 2
  br i1 %more, label %loop, label %exit

exit:
  ret i32 0
}
