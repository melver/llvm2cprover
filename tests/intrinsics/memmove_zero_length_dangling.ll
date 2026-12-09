; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.memmove with a runtime length of zero is a no-op, even on dangling pointers"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "ESBMC times out on a symbolic-length copy through integer-address pointers"
; ---
;
; Kept apart from mem_zero_length_dangling.ll: a third symbolic-length copy through integer
; addresses in one module takes CBMC's solver over a minute.

declare i64 @__CPROVER_nondet_i64()
declare void @__CPROVER_assume(i1)
declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1)

define i32 @main() {
entry:
  %n = call i64 @__CPROVER_nondet_i64()
  %zero = icmp eq i64 %n, 0
  call void @__CPROVER_assume(i1 %zero)
  %dangling = inttoptr i64 4 to ptr
  %other = inttoptr i64 8 to ptr
  call void @llvm.memmove.p0.p0.i64(ptr %dangling, ptr %other, i64 %n, i1 false)
  ret i32 0
}
