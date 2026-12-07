; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an intrinsic routed to a defined memcpy with a contract fails closed: contracts apply at direct calls"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

define ptr @memcpy(ptr %dst, ptr %src, i64 %n) {
  ret ptr %dst
}

define ptr @model_memcpy(ptr %dst, ptr %src, i64 %n) {
  ret ptr %dst
}

define i32 @main() {
  %a = alloca i32
  %b = alloca i32
  call void @llvm.memcpy.p0.p0.i64(ptr %a, ptr %b, i64 4, i1 false)
  ret i32 0
}
