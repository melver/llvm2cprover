; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "loading <8 x i1> from memory fails closed: LLVM reads lanes as bits of one byte, the lowered c_bool vector reads 8 bytes"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %p = alloca i64, align 8
  store i64 0, ptr %p
  store i8 2, ptr %p
  %v = load <8 x i1>, ptr %p
  ; Lane 1 is bit 1 of byte 0, so it is true.
  %l1 = extractelement <8 x i1> %v, i32 1
  call void @__CPROVER_assert(i1 %l1, ptr null)
  ret i32 0
}
