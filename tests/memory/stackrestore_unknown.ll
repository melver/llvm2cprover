; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a stackrestore whose operand is not a known stacksave fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

declare void @llvm.stackrestore(ptr)

define i32 @main(ptr %sp) {
  call void @llvm.stackrestore(ptr %sp)
  ret i32 0
}
