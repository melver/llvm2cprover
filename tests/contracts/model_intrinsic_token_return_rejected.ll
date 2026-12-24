; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Modeling an intrinsic returning token fails closed with a diagnostic"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare token @llvm.coro.id(i32, ptr, ptr, ptr)

define void @coro_id_model(i32 %align, ptr %promise, ptr %coroaddr, ptr %fnaddrs) {
entry:
  ret void
}

define i32 @main() {
entry:
  %id = call token @llvm.coro.id(i32 0, ptr null, ptr null, ptr null)
  ret i32 0
}
