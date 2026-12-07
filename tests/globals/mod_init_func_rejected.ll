; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "Mach-O __mod_init_func fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---

target datalayout = "e-m:o-i64:64-i128:128-n32:64-S128-Fn32"
target triple = "arm64-apple-macosx14.0.0"

@entry = internal global ptr @f, section "__DATA,__mod_init_func,mod_init_funcs"
@llvm.used = appending global [1 x ptr] [ptr @entry], section "llvm.metadata"

define internal void @f() {
  call void @llvm.trap()
  unreachable
}

declare void @llvm.trap()

define i32 @main() {
  ret i32 0
}
