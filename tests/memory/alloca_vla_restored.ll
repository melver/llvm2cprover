; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a dynamic alloca is dead after its stackrestore"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---

declare ptr @llvm.stacksave()
declare void @llvm.stackrestore(ptr)
declare i64 @__CPROVER_nondet_ulong()
declare void @__CPROVER_assume(i1)

define i32 @main() {
entry:
  %n = call i64 @__CPROVER_nondet_ulong()
  %n_ok = icmp ugt i64 %n, 0
  call void @__CPROVER_assume(i1 %n_ok)
  %sp = call ptr @llvm.stacksave()
  %p = alloca i32, i64 %n, align 4
  store i32 1, ptr %p, align 4
  br label %next

next:
  call void @llvm.stackrestore(ptr %sp)
  %v = call i32 @read(ptr %p)
  ret i32 %v
}

; Through a pointer parameter, CBMC's pointer check sees the dead object.
define internal i32 @read(ptr %p) {
  %v = load i32, ptr %p, align 4
  ret i32 %v
}
