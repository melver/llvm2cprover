; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a dynamic alloca in a sibling branch of the stacksave fails closed"
; expected = "TRANSLATION FAILED"
; entry = "test"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i1 @__CPROVER_nondet_bool()

define i32 @test(i64 %n) {
entry:
  br label %loop

loop:
  %c = call i1 @__CPROVER_nondet_bool()
  br i1 %c, label %b1, label %b2

b1:
  %sp = call ptr @llvm.stacksave()
  call void @llvm.stackrestore(ptr %sp)
  br label %latch

b2:
  %p = alloca i32, i64 %n, align 4
  br label %latch

latch:
  %more = call i1 @__CPROVER_nondet_bool()
  br i1 %more, label %loop, label %exit

exit:
  ret i32 0
}
