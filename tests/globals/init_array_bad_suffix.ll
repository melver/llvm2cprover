; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = ".init_array with a non-numeric suffix fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@entry = internal global ptr @f, section ".init_array.foo"
@llvm.used = appending global [1 x ptr] [ptr @entry], section "llvm.metadata"

define internal void @f() {
  call void @llvm.trap()
  unreachable
}

declare void @llvm.trap()

define i32 @main() {
  ret i32 0
}
