; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "performance hints (pause, prefetch, yield, ...) and markers lower to no-ops, even on invalid pointers"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--pointer-check"]
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @__CPROVER_assert(i1, ptr)
declare void @llvm.donothing()
declare void @llvm.sideeffect()
declare void @llvm.prefetch.p0(ptr, i32, i32, i32)
declare void @llvm.x86.sse2.pause()
declare void @llvm.x86.prefetchrs(ptr)
declare void @llvm.riscv.pause()
declare void @llvm.aarch64.hint(i32)
declare void @llvm.arm.hint(i32)
declare void @llvm.aarch64.prefetch(ptr, i32, i32, i32, i32)
declare void @llvm.aarch64.prefetch.ir(ptr)
declare void @llvm.aarch64.range.prefetch(ptr, i32, i32, i64)
declare void @llvm.ppc.dcbt(ptr)
declare void @llvm.ppc.dcbtst(ptr)
declare void @llvm.ppc.dcbtt(ptr)
declare void @llvm.ppc.dcbtstt(ptr)
declare void @llvm.ppc.dcbt.with.hint(ptr, i32)
declare void @llvm.ppc.dcbtst.with.hint(ptr, i32)
declare void @llvm.pseudoprobe(i64, i64, i32, i64)
declare void @llvm.var.annotation.p0.p0(ptr, ptr, ptr, i32, ptr)
declare void @llvm.codeview.annotation(metadata)
declare void @llvm.fake.use(...)

define i32 @main() {
entry:
  %x = alloca i32
  store i32 1, ptr %x
  ; Prefetches never fault, so neither null nor a dangling pointer is dereferenced.
  %wild = getelementptr i8, ptr %x, i64 4096
  call void @llvm.donothing()
  call void @llvm.sideeffect()
  call void @llvm.prefetch.p0(ptr null, i32 0, i32 3, i32 1)
  call void @llvm.prefetch.p0(ptr %wild, i32 1, i32 0, i32 0)
  call void @llvm.x86.sse2.pause()
  call void @llvm.x86.prefetchrs(ptr %wild)
  call void @llvm.riscv.pause()
  call void @llvm.aarch64.hint(i32 0)
  call void @llvm.aarch64.hint(i32 1)
  call void @llvm.aarch64.hint(i32 2)
  call void @llvm.aarch64.hint(i32 3)
  call void @llvm.aarch64.hint(i32 4)
  call void @llvm.aarch64.hint(i32 5)
  call void @llvm.arm.hint(i32 1)
  call void @llvm.aarch64.prefetch(ptr null, i32 0, i32 0, i32 0, i32 1)
  call void @llvm.aarch64.prefetch.ir(ptr %wild)
  call void @llvm.aarch64.range.prefetch(ptr %wild, i32 0, i32 0, i64 0)
  call void @llvm.ppc.dcbt(ptr null)
  call void @llvm.ppc.dcbtst(ptr %wild)
  call void @llvm.ppc.dcbtt(ptr %wild)
  call void @llvm.ppc.dcbtstt(ptr %wild)
  call void @llvm.ppc.dcbt.with.hint(ptr %wild, i32 0)
  call void @llvm.ppc.dcbtst.with.hint(ptr %wild, i32 0)
  ; Profiling, annotation and debug-liveness markers carry no semantics either.
  call void @llvm.pseudoprobe(i64 1, i64 1, i32 0, i64 -1)
  call void @llvm.var.annotation.p0.p0(ptr %x, ptr null, ptr null, i32 0, ptr null)
  call void @llvm.codeview.annotation(metadata !{!"note"})
  call void (...) @llvm.fake.use(i32 poison, ptr %wild)
  %v = load i32, ptr %x
  %ok = icmp eq i32 %v, 1
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
