; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = ".preinit_array, .init_array.N, and .init_array run before the entry, in ELF order"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; esbmc_skip = "--esbmc rejects constructors, which ESBMC does not run"
; ---
;
; Each step computes g = 10 * g + k. The linker places .preinit_array first,
; then .init_array.N by N, then .init_array; clang emits default-priority
; llvm.global_ctors into .init_array and the others into .init_array.N. Within
; one section, entries keep module order. So g ends up 123456.

@g = global i32 0
@llvm.global_ctors = appending global [2 x { i32, ptr, ptr }] [
  { i32, ptr, ptr } { i32 65535, ptr @s4, ptr null },
  { i32, ptr, ptr } { i32 200, ptr @s3, ptr null }]
@init = internal global [2 x ptr] [ptr @s5, ptr @s6], section ".init_array"
@init100 = internal global ptr @s2, section ".init_array.00100"
@preinit = global ptr @s1, section ".preinit_array"
@llvm.used = appending global [3 x ptr] [ptr @init, ptr @init100, ptr @preinit], section "llvm.metadata"

declare void @__CPROVER_assert(i1, ptr)

define internal void @step(i32 %k) {
  %v = load i32, ptr @g
  %m = mul i32 %v, 10
  %w = add i32 %m, %k
  store i32 %w, ptr @g
  ret void
}

define internal void @s1() {
  call void @step(i32 1)
  ret void
}

define internal void @s2() {
  call void @step(i32 2)
  ret void
}

define internal void @s3() {
  call void @step(i32 3)
  ret void
}

define internal void @s4() {
  call void @step(i32 4)
  ret void
}

define internal void @s5() {
  call void @step(i32 5)
  ret void
}

define internal void @s6() {
  call void @step(i32 6)
  ret void
}

define i32 @main() {
  %v = load i32, ptr @g
  %ok = icmp eq i32 %v, 123456
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
