; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Comment-only asm with a memory input needs a model"
; expected = "TRANSLATION FAILED"
; ---

@g = global i32 0

define i32 @main() {
entry:
  %x = call i32 asm "", "=r,*m"(ptr elementtype(i32) @g)
  ret i32 0
}
