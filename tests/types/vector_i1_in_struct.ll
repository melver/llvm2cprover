; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a struct field after <8 x i1> fails closed: LLVM packs the vector into 1 byte, the lowered c_bool vector takes 8, so field 1 would overlap"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

%S = type { <8 x i1>, i8 }

define i32 @main() {
entry:
  %s = alloca %S, align 1
  %p1 = getelementptr %S, ptr %s, i32 0, i32 1
  store i8 42, ptr %p1
  %byte1 = getelementptr i8, ptr %s, i64 1
  store i8 0, ptr %byte1
  %v1 = load i8, ptr %p1
  %ok = icmp eq i8 %v1, 0
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
