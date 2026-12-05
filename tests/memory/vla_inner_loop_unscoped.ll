; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a dynamic alloca in an inner loop is not scoped by the outer loop's stacksave"
; expected = "TRANSLATION FAILED"
; entry = "test"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i1 @__CPROVER_nondet_bool()

define i32 @test(i64 %n) {
entry:
  br label %outer

outer:
  %sp = call ptr @llvm.stacksave()
  br label %inner

inner:
  %p = alloca i32, i64 %n, align 4
  %again = call i1 @__CPROVER_nondet_bool()
  br i1 %again, label %inner, label %latch

latch:
  call void @llvm.stackrestore(ptr %sp)
  %more = call i1 @__CPROVER_nondet_bool()
  br i1 %more, label %outer, label %exit

exit:
  ret i32 0
}
