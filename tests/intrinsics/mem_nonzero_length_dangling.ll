; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.memmove with a nonzero runtime length still checks its pointers"
; expected = "VERIFICATION FAILED"
; entry = "main"
; esbmc_skip = "ESBMC times out on a symbolic-length copy through integer-address pointers"
; ---

declare i64 @__CPROVER_nondet_i64()
declare void @__CPROVER_assume(i1)
declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1)

define i32 @main() {
entry:
  %n = call i64 @__CPROVER_nondet_i64()
  %one = icmp eq i64 %n, 1
  call void @__CPROVER_assume(i1 %one)
  %buf = alloca i8
  %dangling = inttoptr i64 4 to ptr
  call void @llvm.memmove.p0.p0.i64(ptr %buf, ptr %dangling, i64 %n, i1 false)
  ret i32 0
}
