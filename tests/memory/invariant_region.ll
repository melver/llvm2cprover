; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.invariant.start/end are dropped like lifetime markers; memory stays as stored"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---
;
; Writing to the object inside the region is undefined behavior that the
; translation does not detect, as with accesses outside an object's lifetime.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare ptr @llvm.invariant.start.p0(i64, ptr)
declare void @llvm.invariant.end.p0(ptr, i64, ptr)

@g = global i32 0

define i32 @main() {
entry:
  store i32 5, ptr @g
  %region = call ptr @llvm.invariant.start.p0(i64 4, ptr @g)
  %v = load i32, ptr @g
  %ok = icmp eq i32 %v, 5
  call void @__CPROVER_assert(i1 %ok, ptr null)
  call void @llvm.invariant.end.p0(ptr %region, i64 4, ptr @g)
  ret i32 0
}
