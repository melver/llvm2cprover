; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.objectsize answers unknown: -1 for the maximum, 0 for the minimum"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; LLVM always permits the unknown answer. A fortified copy then skips its
; checking path, and the pointer checks report any overflow themselves.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare i64 @llvm.objectsize.i64.p0(ptr, i1, i1, i1)
declare i32 @llvm.objectsize.i32.p0(ptr, i1, i1, i1)

define i32 @main() {
entry:
  %x = alloca [16 x i8]
  %max = call i64 @llvm.objectsize.i64.p0(ptr %x, i1 false, i1 false, i1 false)
  %max_ok = icmp eq i64 %max, -1
  call void @__CPROVER_assert(i1 %max_ok, ptr null)
  %min = call i64 @llvm.objectsize.i64.p0(ptr %x, i1 true, i1 true, i1 true)
  %min_ok = icmp eq i64 %min, 0
  call void @__CPROVER_assert(i1 %min_ok, ptr null)
  %narrow = call i32 @llvm.objectsize.i32.p0(ptr null, i1 false, i1 true, i1 false)
  %narrow_ok = icmp eq i32 %narrow, -1
  call void @__CPROVER_assert(i1 %narrow_ok, ptr null)
  ret i32 0
}
