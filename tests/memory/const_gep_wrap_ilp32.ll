; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "constant GEP indices wrap to a 32-bit index width"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---
;
; LLVM truncates GEP indices to the index width, so on ILP32 an offset of
; 2^32 + 4 and -2^33 + 4 are both 4.

target datalayout = "e-m:e-p:32:32-p270:32:32-p271:32:32-p272:64:64-i128:128-f64:32:64-f80:32-n8:16:32-S128"
target triple = "i386-unknown-linux-gnu"

@a = global [3 x i32] [i32 10, i32 20, i32 30]
@next = global ptr getelementptr (i8, ptr @a, i64 4294967300)
@prev = global ptr getelementptr (i8, ptr @a, i64 -8589934588)

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
  %next = load ptr, ptr @next
  %v = load i32, ptr %next
  %ok = icmp eq i32 %v, 20
  call void @__CPROVER_assert(i1 %ok, ptr null)
  %prev = load ptr, ptr @prev
  %w = load i32, ptr %prev
  %ok2 = icmp eq i32 %w, 20
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  ret i32 0
}
