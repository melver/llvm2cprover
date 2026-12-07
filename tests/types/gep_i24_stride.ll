; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a getelementptr over i24 fails closed: LLVM steps by the 4-byte alloc size, the lowered type by 3 bytes"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %buf = alloca i64, align 8
  store i64 0, ptr %buf
  %e1 = getelementptr i24, ptr %buf, i64 1
  store i24 7, ptr %e1
  %b4 = getelementptr i8, ptr %buf, i64 4
  %v4 = load i8, ptr %b4
  %ok = icmp eq i8 %v4, 7
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
