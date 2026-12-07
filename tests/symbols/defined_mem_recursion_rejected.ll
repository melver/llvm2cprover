; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.memcpy inside the memcpy it would call fails closed instead of recursing"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

define ptr @memcpy(ptr %dst, ptr %src, i64 %n) {
entry:
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 %n, i1 false)
  ret ptr %dst
}

define i32 @main() {
entry:
  %a = alloca i32
  %b = alloca i32
  store i32 7, ptr %b
  %r = call ptr @memcpy(ptr %a, ptr %b, i64 4)
  ret i32 0
}
