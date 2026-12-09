; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.memcpy and llvm.memset with a runtime length of zero are no-ops, even on dangling pointers"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "ESBMC times out on a symbolic-length copy through integer-address pointers"
; ---

declare i64 @__CPROVER_nondet_i64()
declare void @__CPROVER_assume(i1)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)

define i32 @main() {
entry:
  %n = call i64 @__CPROVER_nondet_i64()
  %zero = icmp eq i64 %n, 0
  call void @__CPROVER_assume(i1 %zero)
  %dangling = inttoptr i64 4 to ptr
  %other = inttoptr i64 8 to ptr
  call void @llvm.memcpy.p0.p0.i64(ptr %dangling, ptr %other, i64 %n, i1 false)
  call void @llvm.memset.p0.i64(ptr %dangling, i8 0, i64 %n, i1 false)
  ret i32 0
}
