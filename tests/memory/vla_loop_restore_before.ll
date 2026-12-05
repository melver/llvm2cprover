; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a loop VLA after its scope's restore in the same block fails closed"
; expected = "TRANSLATION FAILED"
; entry = "test"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i1 @__CPROVER_nondet_bool()
declare void @__CPROVER_assume(i1)

define i32 @test(i64 %n) {
entry:
  br label %loop

loop:
  %sp = call ptr @llvm.stacksave()
  call void @llvm.stackrestore(ptr %sp)
  %a = alloca i32, i64 %n, align 4
  %more = call i1 @__CPROVER_nondet_bool()
  br i1 %more, label %loop, label %exit

exit:
  ret i32 0
}
