; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "invariant-group, annotation, arithmetic-fence and ssa.copy intrinsics return their operand"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "test"
; esbmc_skip = "ESBMC mis-evaluates byte_extract of NaN"
; cbmc_flags = ["--pointer-check"]
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare ptr @llvm.launder.invariant.group.p0(ptr)
declare ptr @llvm.strip.invariant.group.p0(ptr)
declare ptr @llvm.ptr.annotation.p0.p0(ptr, ptr, ptr, i32, ptr)
declare i32 @llvm.annotation.i32.p0(i32, ptr, ptr, i32)
declare float @llvm.arithmetic.fence.f32(float)
declare i64 @llvm.ssa.copy.i64(i64)

define i32 @test(i32 %n, float %f, i64 %w) {
entry:
  %x = alloca i32
  store i32 7, ptr %x
  %laundered = call ptr @llvm.launder.invariant.group.p0(ptr %x)
  %stripped = call ptr @llvm.strip.invariant.group.p0(ptr %laundered)
  %annotated = call ptr @llvm.ptr.annotation.p0.p0(ptr %stripped, ptr null, ptr null, i32 0, ptr null)
  %v = load i32, ptr %annotated
  %v_ok = icmp eq i32 %v, 7
  call void @__CPROVER_assert(i1 %v_ok, ptr null)
  %same = icmp eq ptr %annotated, %x
  call void @__CPROVER_assert(i1 %same, ptr null)

  %a = call i32 @llvm.annotation.i32.p0(i32 %n, ptr null, ptr null, i32 0)
  %a_ok = icmp eq i32 %a, %n
  call void @__CPROVER_assert(i1 %a_ok, ptr null)

  %fenced = call float @llvm.arithmetic.fence.f32(float %f)
  %fb = bitcast float %fenced to i32
  %ib = bitcast float %f to i32
  %f_ok = icmp eq i32 %fb, %ib
  call void @__CPROVER_assert(i1 %f_ok, ptr null)

  %c = call i64 @llvm.ssa.copy.i64(i64 %w)
  %c_ok = icmp eq i64 %c, %w
  call void @__CPROVER_assert(i1 %c_ok, ptr null)
  ret i32 0
}
