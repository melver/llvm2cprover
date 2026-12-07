; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Definitions of C runtime functions CBMC models run their bodies: a direct call (unlink), llvm.memcpy (memcpy), and llvm.memset (memset with an int fill value)"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "--esbmc rejects definitions of functions ESBMC models"
; ---

declare void @__CPROVER_assert(i1, ptr)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)

@ran = global i32 0
@fill = global i32 0

define i32 @unlink(ptr %path) {
entry:
  ret i32 42
}

define ptr @memcpy(ptr %dst, ptr %src, i64 %n) {
entry:
  store i32 1, ptr @ran
  ret ptr %dst
}

define ptr @memset(ptr %dst, i32 %c, i64 %n) {
entry:
  store i32 %c, ptr @fill
  ret ptr %dst
}

define i32 @main() {
entry:
  %r = call i32 @unlink(ptr null)
  %ok0 = icmp eq i32 %r, 42
  call void @__CPROVER_assert(i1 %ok0, ptr null)

  %a = alloca i32
  %b = alloca i32
  store i32 7, ptr %b
  call void @llvm.memcpy.p0.p0.i64(ptr %a, ptr %b, i64 4, i1 false)
  %ran = load i32, ptr @ran
  %ok1 = icmp eq i32 %ran, 1
  call void @__CPROVER_assert(i1 %ok1, ptr null)

  call void @llvm.memset.p0.i64(ptr %a, i8 -1, i64 4, i1 false)
  %fill = load i32, ptr @fill
  %ok2 = icmp eq i32 %fill, 255
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  ret i32 0
}
