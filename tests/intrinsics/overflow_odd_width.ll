; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "with.overflow intrinsics on padded odd-width integer structs (i24, i33)"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "ESBMC mis-models CBMC overflow_result expressions"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare { i33, i1 } @llvm.sadd.with.overflow.i33(i33, i33)
declare { i24, i1 } @llvm.uadd.with.overflow.i24(i24, i24)

define i32 @main() {
entry:
  %r1 = call { i33, i1 } @llvm.sadd.with.overflow.i33(i33 4294967295, i33 1)
  %r2 = call { i33, i1 } @llvm.sadd.with.overflow.i33(i33 10, i33 20)

  ; Pass through `select` to also exercise reading fields back from the lowered struct symbol.
  %sel = select i1 true, { i33, i1 } %r1, { i33, i1 } %r2
  %v1 = extractvalue { i33, i1 } %sel, 0
  %o1 = extractvalue { i33, i1 } %sel, 1
  %c1 = icmp eq i33 %v1, -4294967296
  call void @__CPROVER_assert(i1 %c1, ptr null)
  call void @__CPROVER_assert(i1 %o1, ptr null)

  %v2 = extractvalue { i33, i1 } %r2, 0
  %o2 = extractvalue { i33, i1 } %r2, 1
  %c2 = icmp eq i33 %v2, 30
  %no2 = xor i1 %o2, true
  call void @__CPROVER_assert(i1 %c2, ptr null)
  call void @__CPROVER_assert(i1 %no2, ptr null)

  %r3 = call { i24, i1 } @llvm.uadd.with.overflow.i24(i24 16777215, i24 1)
  %v3 = extractvalue { i24, i1 } %r3, 0
  %o3 = extractvalue { i24, i1 } %r3, 1
  %c3 = icmp eq i24 %v3, 0
  call void @__CPROVER_assert(i1 %c3, ptr null)
  call void @__CPROVER_assert(i1 %o3, ptr null)

  ret i32 0
}
