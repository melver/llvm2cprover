; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "ptrtoaddr of a pointer with a narrower address width keeps the low address bits"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p:64:64:64:32-i64:64-i128:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)

@value = global i32 9

define i32 @main() {
entry:
  %int = ptrtoint ptr @value to i64
  %low = trunc i64 %int to i32
  %addr = ptrtoaddr ptr @value to i32
  %same = icmp eq i32 %addr, %low
  call void @__CPROVER_assert(i1 %same, ptr null)
  ret i32 0
}
