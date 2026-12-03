; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a hint outside nop/yield/wfe/wfi/sev/sevl (here AArch64 XPACLRI, which rewrites LR) fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:e-i8:8:32-i16:16:32-i64:64-i128:128-n32:64-S128-Fn32"
target triple = "aarch64-unknown-linux-gnu"

declare void @llvm.aarch64.hint(i32)

define i32 @main() {
entry:
  call void @llvm.aarch64.hint(i32 7)
  ret i32 0
}
