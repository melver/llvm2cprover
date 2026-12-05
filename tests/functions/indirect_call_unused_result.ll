; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an indirect call whose result is unused may target a void function"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; CBMC's function-pointer removal admits a void candidate for a call typed
; `i32` only if the call has no left-hand side.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define internal void @fn(ptr %p) {
  %v = load i32, ptr %p
  %ok = icmp eq i32 %v, 10
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret void
}

define i32 @main() {
  %x = alloca i32
  store i32 10, ptr %x
  %slot = alloca ptr
  store ptr @fn, ptr %slot
  %f = load ptr, ptr %slot
  %r = call i32 %f(ptr %x)
  ret i32 0
}
