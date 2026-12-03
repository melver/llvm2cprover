; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an unsupported call with a metadata operand fails closed with a diagnostic, not a crash"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare i1 @llvm.type.test(ptr, metadata)

@g = global i32 0

define i32 @main() {
entry:
  %ok = call i1 @llvm.type.test(ptr @g, metadata !"_ZTS1A")
  %r = zext i1 %ok to i32
  ret i32 %r
}
