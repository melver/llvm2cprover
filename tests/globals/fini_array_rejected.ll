; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = ".fini_array fails closed: it runs after the entry returns"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

@entry = internal global ptr @f, section ".fini_array"
@llvm.used = appending global [1 x ptr] [ptr @entry], section "llvm.metadata"

define internal void @f() {
  call void @llvm.trap()
  unreachable
}

declare void @llvm.trap()

define i32 @main() {
  ret i32 0
}
