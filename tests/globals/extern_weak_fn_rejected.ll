; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "an extern_weak function may resolve to null, so it fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

declare extern_weak void @weak_fn()

define i32 @main() {
  %present = icmp ne ptr @weak_fn, null
  %r = zext i1 %present to i32
  ret i32 %r
}
