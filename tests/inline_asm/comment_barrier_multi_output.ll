; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Comment-only asm with two outputs needs a model"
; expected = "TRANSLATION FAILED"
; ---

@g = global i32 0

define i32 @main() {
entry:
  %x = call { i32, i32 } asm sideeffect "# x", "=r,=r,0"(i32 7)
  ret i32 0
}
