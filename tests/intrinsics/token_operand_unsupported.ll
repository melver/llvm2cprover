; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an unsupported call with a token operand fails closed with a diagnostic, not a crash"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @llvm.coro.end(ptr, i1, token)

define i32 @main() {
entry:
  call void @llvm.coro.end(ptr null, i1 false, token none)
  ret i32 0
}
