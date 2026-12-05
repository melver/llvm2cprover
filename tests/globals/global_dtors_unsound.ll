; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.global_dtors are dropped under --unsound=global-dtors"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--unsound=global-dtors"]
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@llvm.global_dtors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @fini, ptr null }]

define internal void @fini() {
  call void @llvm.trap()
  unreachable
}

declare void @llvm.trap()

define i32 @main() {
  ret i32 0
}
