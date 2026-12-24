; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "External global of opaque struct type has a non-null address"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

%struct.fwd = type opaque
@ext_obj = external global %struct.fwd

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %non_null = icmp ne ptr @ext_obj, null
  call void @__CPROVER_assert(i1 %non_null, ptr null)
  ret i32 0
}
