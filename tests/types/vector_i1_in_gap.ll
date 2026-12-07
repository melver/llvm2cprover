; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a <8 x i1> field fails closed even when its lowered 8 bytes fit the gap before the next field"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

%S = type { <8 x i1>, i64 }

define i32 @main() {
entry:
  %s = alloca %S, align 1
  store i8 3, ptr %s
  %v = load i8, ptr %s
  %ok = icmp eq i8 %v, 3
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
