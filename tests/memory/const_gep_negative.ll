; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "constant GEPs with negative and 4 GiB offsets keep their sign and width"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---
;
; Clang folds `a - 1` into a byte GEP with offset -4.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@a = global [3 x i32] [i32 10, i32 20, i32 30]
@before = global ptr getelementptr inbounds (i8, ptr @a, i64 -4)
@last = global ptr getelementptr ([3 x i32], ptr @a, i64 0, i64 -1)
@far = global ptr getelementptr (i8, ptr @a, i64 4294967304)

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  ; p[2] with p = a - 1
  %p = getelementptr inbounds i8, ptr getelementptr inbounds (i8, ptr @a, i64 -4), i64 8
  %v = load i32, ptr %p
  %ok = icmp eq i32 %v, 20
  call void @__CPROVER_assert(i1 %ok, ptr null)

  %before = load ptr, ptr @before
  %q = getelementptr i32, ptr %before, i64 3
  %w = load i32, ptr %q
  %ok2 = icmp eq i32 %w, 30
  call void @__CPROVER_assert(i1 %ok2, ptr null)

  %last = load ptr, ptr @last
  %r = getelementptr i32, ptr %last, i64 1
  %x = load i32, ptr %r
  %ok3 = icmp eq i32 %x, 10
  call void @__CPROVER_assert(i1 %ok3, ptr null)

  ; 2^32 + 8 must not truncate to 8.
  %far = load ptr, ptr @far
  %s = getelementptr i8, ptr %far, i64 -4294967296
  %y = load i32, ptr %s
  %ok4 = icmp eq i32 %y, 30
  call void @__CPROVER_assert(i1 %ok4, ptr null)
  ret i32 0
}
