; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a stackrestore in a function with metadata operands lowers"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "test"
; ---
;
; Finding the allocas a restore frees must not read the operands of other
; instructions, which may be metadata.

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare void @llvm.experimental.noalias.scope.decl(metadata)

define i32 @test(i64 %n) {
  call void @llvm.experimental.noalias.scope.decl(metadata !0)
  %sp = call ptr @llvm.stacksave()
  %a = alloca i32, i64 %n, align 4
  call void @llvm.stackrestore(ptr %sp)
  ret i32 0
}

!0 = !{!1}
!1 = distinct !{!1, !2}
!2 = distinct !{!2}
