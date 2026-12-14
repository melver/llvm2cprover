; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "an assigns helper returning a typeless (i8) GEP without __llvm2cprover_object_upto fails closed"
; ---

define i32 @target(ptr %p) {
entry:
  ret i32 0
}

; Clang's form of `p + 0`: a byte GEP conveys no pointee type, so it would make a one-byte frame.
define ptr @assigns_target(ptr %p) {
entry:
  %element = getelementptr inbounds i8, ptr %p, i64 0
  ret ptr %element
}
