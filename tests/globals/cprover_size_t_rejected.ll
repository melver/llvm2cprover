; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a declaration naming a seeded CBMC typedef is rejected"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@__CPROVER_size_t = external global i64

define i64 @main() {
  %v = load i64, ptr @__CPROVER_size_t
  ret i64 %v
}
