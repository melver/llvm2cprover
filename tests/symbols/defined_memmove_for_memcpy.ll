; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.memcpy calls the module's own memmove when it defines no memcpy"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "--esbmc rejects definitions of functions ESBMC models"
; ---

declare void @__CPROVER_assert(i1, ptr)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

@ran = global i32 0

define ptr @memmove(ptr %dst, ptr %src, i64 %n) {
entry:
  store i32 1, ptr @ran
  ret ptr %dst
}

define i32 @main() {
entry:
  %a = alloca i32
  %b = alloca i32
  store i32 7, ptr %b
  call void @llvm.memcpy.p0.p0.i64(ptr %a, ptr %b, i64 4, i1 false)
  %ran = load i32, ptr @ran
  %ok = icmp eq i32 %ran, 1
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
