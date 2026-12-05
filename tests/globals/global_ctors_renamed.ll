; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "llvm.global_ctors run under --rename-prefix"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "v1_main"
; translator_flags = ["--rename-prefix", "v1_"]
; esbmc_skip = "--esbmc rejects constructors, which ESBMC does not run"
; ---
;
; The entries are listed out of priority order: `late` (65535) must run after
; `early` (101), so `g` ends up 2 * (0 + 1) = 2, not 2 * 0 + 1 = 1.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@g = global i32 0
@llvm.global_ctors = appending global [2 x { i32, ptr, ptr }] [
  { i32, ptr, ptr } { i32 65535, ptr @late, ptr null },
  { i32, ptr, ptr } { i32 101, ptr @early, ptr null }]

declare void @__CPROVER_assert(i1, ptr)

define internal void @early() {
  %v = load i32, ptr @g
  %w = add i32 %v, 1
  store i32 %w, ptr @g
  ret void
}

define internal void @late() {
  %v = load i32, ptr @g
  %w = mul i32 %v, 2
  store i32 %w, ptr @g
  ret void
}

define i32 @main() {
  %v = load i32, ptr @g
  %ok = icmp eq i32 %v, 2
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
