; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "null structor entries are skipped and an empty llvm.global_dtors is accepted"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "--esbmc rejects constructors, which ESBMC does not run"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@g = global i32 0
@llvm.global_ctors = appending global [2 x { i32, ptr, ptr }] [
  { i32, ptr, ptr } { i32 65535, ptr null, ptr null },
  { i32, ptr, ptr } { i32 65535, ptr @init, ptr null }]
@llvm.global_dtors = appending global [0 x { i32, ptr, ptr }] zeroinitializer

declare void @__CPROVER_assert(i1, ptr)

define internal void @init() {
  store i32 1, ptr @g
  ret void
}

define i32 @main() {
  %v = load i32, ptr @g
  %ok = icmp eq i32 %v, 1
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
