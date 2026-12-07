; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = ".fini_array is dropped under --unsound=global-dtors"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--unsound=global-dtors"]
; ---

@fini = internal global ptr @f, section ".fini_array.00100"
@llvm.used = appending global [1 x ptr] [ptr @fini], section "llvm.metadata"

define internal void @f() {
  call void @llvm.trap()
  unreachable
}

declare void @llvm.trap()

define i32 @main() {
  ret i32 0
}
