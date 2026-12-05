; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a dynamic alloca in a loop without a stacksave there fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---
;
; Each iteration gets fresh memory that outlives the loop, but the VLA is one
; object that a back-edge kills.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

define internal ptr @f(i64 %n) {
entry:
  br label %header

header:
  %i = phi i64 [ 0, %entry ], [ %i.next, %body ]
  %p = phi ptr [ null, %entry ], [ %a, %body ]
  %done = icmp uge i64 %i, 1
  br i1 %done, label %exit, label %body

exit:
  ret ptr %p

body:
  %a = alloca i32, i64 %n, align 4
  store i32 7, ptr %a, align 4
  %i.next = add i64 %i, 1
  br label %header
}

define i32 @main() {
  %p = call ptr @f(i64 1)
  %v = load i32, ptr %p, align 4
  ret i32 %v
}
