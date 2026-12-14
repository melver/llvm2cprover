; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; description = "__llvm2cprover_object_upto sizes assigns frames that typeless (i8) GEPs address"
; expected = "VERIFICATION FAILED"
; entry = "caller"
; translator_flags = ["--replace-with-contract", "target"]
; cbmc_flags = ["--no-standard-checks"]
; esbmc_skip = "ESBMC cannot read a pointer back from a havocked byte array (\"Unexpected type in int/ptr typecast\")"
; ---

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@msg = private constant [33 x i8] c"target may write x through p.ptr\00"

declare ptr @__llvm2cprover_object_upto(ptr, i64)
declare void @__CPROVER_assert(i1, ptr)

; struct S { int *ptr; }: write through the pre-state p->ptr, then clear it.
define i32 @target(ptr %p) {
  %old = load ptr, ptr %p
  store ptr null, ptr %p
  store i32 5, ptr %old
  ret i32 0
}

; Clang's form of `&p->ptr` and `p->ptr + 0`: byte GEPs carry no pointee type, so only the
; marker's size makes the frames 8 and 4 bytes. One-byte frames would make `ensures`
; unsatisfiable and the assertion vacuously true.
define ptr @assigns_ptr(ptr %p) {
  %field = getelementptr inbounds i8, ptr %p, i64 0
  %frame = call ptr @__llvm2cprover_object_upto(ptr %field, i64 8)
  ret ptr %frame
}

define ptr @assigns_pointee(ptr %p) {
  %old = load ptr, ptr %p
  %element = getelementptr inbounds i8, ptr %old, i64 0
  %frame = call ptr @__llvm2cprover_object_upto(ptr %element, i64 4)
  ret ptr %frame
}

define i1 @ensures_target(ptr %p, i32 %result) {
  %ptr = load ptr, ptr %p
  %cleared = icmp eq ptr %ptr, null
  %zero = icmp eq i32 %result, 0
  %ok = and i1 %cleared, %zero
  ret i1 %ok
}

define i32 @caller() {
  %x = alloca i32
  %s = alloca ptr
  store i32 0, ptr %x
  store ptr %x, ptr %s
  %r = call i32 @target(ptr %s)
  %v = load i32, ptr %x
  %unchanged = icmp eq i32 %v, 0
  call void @__CPROVER_assert(i1 %unchanged, ptr @msg)
  ret i32 0
}
