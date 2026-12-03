; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "module-level assembly fails closed by default, even when --entry prunes"
; expected = "TRANSLATION FAILED"
; entry = "main"
; translator_flags = ["--entry", "main"]
; ---
;
; Module assembly can run code outside any call path (e.g. an .init_array
; entry), so pruning to the cone of influence does not make it dead.

module asm ".section .init_array,\22aw\22"
module asm ".quad ctor"

define i32 @main() {
entry:
  ret i32 0
}
