; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "GEP indices narrower than the index width are sign-extended"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---
;
; Coroutine lowering steps from the promise back to the frame with `i32 -16`;
; zero-extending such an index lands 4 GiB past the object.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %a = alloca [4 x i32]
  store [4 x i32] [i32 10, i32 11, i32 12, i32 13], ptr %a
  %p = getelementptr inbounds [4 x i32], ptr %a, i64 0, i64 2
  %q = getelementptr inbounds i8, ptr %p, i32 -4
  %v = load i32, ptr %q
  %v_ok = icmp eq i32 %v, 11
  call void @__CPROVER_assert(i1 %v_ok, ptr null)
  %r = getelementptr inbounds i32, ptr %p, i16 -2
  %w = load i32, ptr %r
  %w_ok = icmp eq i32 %w, 10
  call void @__CPROVER_assert(i1 %w_ok, ptr null)
  %s = getelementptr [4 x i32], ptr %a, i64 0, i8 -1
  %t = getelementptr i32, ptr %s, i64 4
  %u = load i32, ptr %t
  %u_ok = icmp eq i32 %u, 13
  call void @__CPROVER_assert(i1 %u_ok, ptr null)
  ret i32 0
}
