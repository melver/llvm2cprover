; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "constant GEPs step by their source type's layout: i8 GEPs keep the root's bounds, other source types fold to bytes, and pointer-slot tables are indexed in bytes"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---
;
; @t is accessed only as `ptr` at multiples of 8, so it is lowered as `void *[4]`. GEP indices
; over its LLVM type `[32 x i8]` are bytes, not slots.

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@buf = global [16 x i8] c"\00\00\00\00\01\00\00\00\00\00\00\00\00\00\00\00"
@p = global ptr getelementptr (i8, ptr @buf, i64 4)
@q = global ptr getelementptr (i8, ptr @buf, i64 -4)

@raw = global [16 x i8] c"\00\00\00\00\01\00\00\00\07\00\00\00\09\00\00\00"
@a = global [4 x i32] [i32 1, i32 2, i32 3, i32 4]
; Byte 4, not byte 1.
@second_u32 = global ptr getelementptr (i32, ptr @raw, i64 1)
; Field 1 of the second { i32, i32 }: byte 8 + 4.
@pair_field = global ptr getelementptr ({ i32, i32 }, ptr @raw, i64 1, i32 1)
; One past the end of @a, 16 bytes in, not &a[1].
@a_end = global ptr getelementptr ([4 x i32], ptr @a, i64 1)

@t = internal global [32 x i8] zeroinitializer, align 8
@x = global i32 0

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  ; An i8 GEP into a byte array keeps the array's bounds for wider loads.
  %p = load ptr, ptr @p
  %v = load i32, ptr %p
  %ok0 = icmp eq i32 %v, 1
  call void @__CPROVER_assert(i1 %ok0, ptr null)
  %q = load ptr, ptr @q
  %back = getelementptr i8, ptr %q, i64 8
  %w = load i32, ptr %back
  %ok1 = icmp eq i32 %w, 1
  call void @__CPROVER_assert(i1 %ok1, ptr null)

  ; Source element types other than the root's step by their own layout.
  %s = load ptr, ptr @second_u32
  %sv = load i32, ptr %s
  %ok2 = icmp eq i32 %sv, 1
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  %f = load ptr, ptr @pair_field
  %fv = load i32, ptr %f
  %ok3 = icmp eq i32 %fv, 9
  call void @__CPROVER_assert(i1 %ok3, ptr null)
  %inline = load i32, ptr getelementptr (i32, ptr @raw, i64 2)
  %ok4 = icmp eq i32 %inline, 7
  call void @__CPROVER_assert(i1 %ok4, ptr null)
  %e = load ptr, ptr @a_end
  %ei = ptrtoint ptr %e to i64
  %ai = ptrtoint ptr @a to i64
  %d = sub i64 %ei, %ai
  %ok5 = icmp eq i64 %d, 16
  call void @__CPROVER_assert(i1 %ok5, ptr null)

  ; Typed GEPs into a pointer-slot table address the right byte.
  store ptr @x, ptr getelementptr ([32 x i8], ptr @t, i64 0, i64 16), align 8
  %ta = load ptr, ptr getelementptr ([8 x i8], ptr @t, i64 2), align 8
  %ok6 = icmp eq ptr %ta, @x
  call void @__CPROVER_assert(i1 %ok6, ptr null)
  %tb = load ptr, ptr getelementptr (ptr, ptr @t, i64 2), align 8
  %ok7 = icmp eq ptr %tb, @x
  call void @__CPROVER_assert(i1 %ok7, ptr null)
  %tc = load ptr, ptr getelementptr (i8, ptr @t, i64 8), align 8
  %ok8 = icmp eq ptr %tc, null
  call void @__CPROVER_assert(i1 %ok8, ptr null)
  ret i32 0
}
