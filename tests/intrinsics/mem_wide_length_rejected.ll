; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a memory intrinsic length wider than size_t fails closed: narrowing it would wrap"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @llvm.memset.p0.i128(ptr, i8, i128, i1)

define i32 @main() {
entry:
  %a = alloca i8
  ; 2^64 + 1 bytes: as size_t it would wrap to 1, an in-bounds store.
  call void @llvm.memset.p0.i128(ptr %a, i8 0, i128 18446744073709551617, i1 false)
  ret i32 0
}
