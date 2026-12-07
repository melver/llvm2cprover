; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an extern_weak global may resolve to null, so it fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@weak_sym = extern_weak global i32

define i32 @main() {
  %present = icmp ne ptr @weak_sym, null
  %r = zext i1 %present to i32
  ret i32 %r
}
