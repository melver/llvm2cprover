; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Signature-qualified inline asm models disambiguate polymorphic sites in one function"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

define i32 @model_i32(i32 %x) {
entry:
  %r = add i32 %x, 1
  ret i32 %r
}

define i64 @model_i64(i64 %x) {
entry:
  %r = add i64 %x, 2
  ret i64 %r
}

define i32 @main() {
entry:
  %a = call i32 asm "nop # $0 $1", "=r,r"(i32 10)
  %b = call i64 asm "nop # $0 $1", "=r,r"(i64 20)
  %a_ok = icmp eq i32 %a, 11
  %b_ok = icmp eq i64 %b, 22
  call void @__CPROVER_assert(i1 %a_ok, ptr null)
  call void @__CPROVER_assert(i1 %b_ok, ptr null)
  ret i32 0
}
