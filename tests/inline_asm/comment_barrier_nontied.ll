; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Comment-only asm with an untied register input needs a model"
; expected = "TRANSLATION FAILED"
; ---

@g = global i32 0

define i32 @main() {
entry:
  %x = call i32 asm sideeffect "# barrier", "={ax},{cx},~{dirflag},~{fpsr},~{flags}"(i32 0)
  ret i32 0
}
