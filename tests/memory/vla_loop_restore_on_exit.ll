; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a dynamic alloca whose loop restores its stack only on an early exit fails closed"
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
  %sp = call ptr @llvm.stacksave()
  %p = alloca i32, i64 %n, align 4
  %stop = call i1 @__CPROVER_nondet_bool()
  br i1 %stop, label %exit, label %loop

exit:
  call void @llvm.stackrestore(ptr %sp)
  ret i32 0
}
