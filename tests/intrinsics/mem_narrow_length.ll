; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "memory intrinsics take a length of any integer width, i1 included"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---

declare i1 @__CPROVER_nondet_bool()
declare void @__CPROVER_assert(i1, ptr)
declare void @llvm.memcpy.p0.p0.i32(ptr, ptr, i32, i1)
declare void @llvm.memmove.p0.p0.i1(ptr, ptr, i1, i1)
declare void @llvm.memset.p0.i32(ptr, i8, i32, i1)

define i32 @main() {
entry:
  %a = alloca i32
  %b = alloca i32
  store i32 7, ptr %b
  call void @llvm.memcpy.p0.p0.i32(ptr %a, ptr %b, i32 4, i1 false)
  %va = load i32, ptr %a
  %ok1 = icmp eq i32 %va, 7
  call void @__CPROVER_assert(i1 %ok1, ptr null)

  ; A symbolic i1 length copies one byte or nothing.
  %one = call i1 @__CPROVER_nondet_bool()
  store i32 0, ptr %a
  call void @llvm.memmove.p0.p0.i1(ptr %a, ptr %b, i1 %one, i1 false)
  %lo = load i8, ptr %a
  %copied = icmp eq i8 %lo, 7
  %ok2 = icmp eq i1 %copied, %one
  call void @__CPROVER_assert(i1 %ok2, ptr null)

  call void @llvm.memset.p0.i32(ptr %a, i8 1, i32 4, i1 false)
  %vs = load i32, ptr %a
  %ok3 = icmp eq i32 %vs, 16843009
  call void @__CPROVER_assert(i1 %ok3, ptr null)
  ret i32 0
}
