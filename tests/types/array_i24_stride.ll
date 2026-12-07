; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "[N x i24] fails closed: LLVM strides elements by the 4-byte alloc size, the lowered array by 3 bytes"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %arr = alloca [4 x i24], align 4
  store [4 x i24] zeroinitializer, ptr %arr
  %e1 = getelementptr [4 x i24], ptr %arr, i64 0, i64 1
  store i24 7, ptr %e1
  %b4 = getelementptr i8, ptr %arr, i64 4
  %v4 = load i8, ptr %b4
  %ok = icmp eq i8 %v4, 7
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
