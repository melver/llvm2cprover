; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a stacksave restored on two exit paths kills its VLA on both"
; expected = "VERIFICATION FAILED"
; entry = "test"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i1 @__CPROVER_nondet_bool()

declare void @__CPROVER_assume(i1)

define internal i32 @read(ptr %p) {
  %v = load i32, ptr %p, align 4
  ret i32 %v
}

define i32 @test(i64 %n) {
entry:
  %pos = icmp ugt i64 %n, 0
  call void @__CPROVER_assume(i1 %pos)
  %small = icmp ult i64 %n, 16
  call void @__CPROVER_assume(i1 %small)
  %sp = call ptr @llvm.stacksave()
  %p = alloca i32, i64 %n, align 4
  store i32 1, ptr %p, align 4
  %c = call i1 @__CPROVER_nondet_bool()
  br i1 %c, label %early, label %late

early:
  call void @llvm.stackrestore(ptr %sp)
  ret i32 0

late:
  call void @llvm.stackrestore(ptr %sp)
  %v = call i32 @read(ptr %p)
  ret i32 %v
}
