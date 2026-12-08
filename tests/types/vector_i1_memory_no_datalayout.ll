; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a module without a datalayout uses LLVM's default layout, so <8 x i1> in memory still fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %p = alloca i64, align 8
  store i64 0, ptr %p
  store i8 2, ptr %p
  %v = load <8 x i1>, ptr %p
  ; Lane 1 is bit 1 of byte 0, so it is true.
  %l1 = extractelement <8 x i1> %v, i32 1
  call void @__CPROVER_assert(i1 %l1, ptr null)
  ret i32 0
}
