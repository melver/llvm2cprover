; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "--unsound=module-asm ignores module-level assembly"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--unsound=module-asm"]
; ---

module asm ".symver memcpy, memcpy@GLIBC_2.2.5"

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  call void @__CPROVER_assert(i1 true, ptr null)
  ret i32 0
}
