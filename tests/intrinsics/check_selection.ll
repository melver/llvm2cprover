; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "check-selection intrinsics may return either value at each call"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; The compiler may choose either value per call, so two calls of each can differ.
; The assertion fails only if all three pairs can differ at once: a constant
; lowering of any one intrinsic makes it hold.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare i1 @llvm.allow.runtime.check(metadata)
declare i1 @llvm.allow.ubsan.check(i8)
declare i1 @llvm.experimental.widenable.condition()

define i32 @main() {
entry:
  %r1 = call i1 @llvm.allow.runtime.check(metadata !"check")
  %r2 = call i1 @llvm.allow.runtime.check(metadata !"check")
  %u1 = call i1 @llvm.allow.ubsan.check(i8 3)
  %u2 = call i1 @llvm.allow.ubsan.check(i8 3)
  %w1 = call i1 @llvm.experimental.widenable.condition()
  %w2 = call i1 @llvm.experimental.widenable.condition()
  %r = icmp ne i1 %r1, %r2
  %u = icmp ne i1 %u1, %u2
  %w = icmp ne i1 %w1, %w2
  %ru = and i1 %r, %u
  %all = and i1 %ru, %w
  %never = xor i1 %all, true
  call void @__CPROVER_assert(i1 %never, ptr null)
  ret i32 0
}
