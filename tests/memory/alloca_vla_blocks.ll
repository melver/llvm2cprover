; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "a dynamic alloca stays live in later basic blocks"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; cbmc_flags = ["--unwind", "5", "--unwinding-assertions"]
; ---
;
; LLVM frees a dynamic alloca only at `stackrestore` or return. The VLA is
; filled in a loop and read after it, in blocks other than its own; the
; branch around it jumps past its declaration.

declare i64 @__CPROVER_nondet_ulong()
declare void @__CPROVER_assume(i1)
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %n = call i64 @__CPROVER_nondet_ulong()
  %n_ok = icmp ult i64 %n, 4
  call void @__CPROVER_assume(i1 %n_ok)
  %len = add i64 %n, 1
  %c = icmp eq i64 %n, 3
  br i1 %c, label %done, label %vla

vla:
  %p = alloca i32, i64 %len, align 4
  br label %fill

fill:
  %i = phi i64 [ 0, %vla ], [ %i.next, %fill ]
  %elt = getelementptr inbounds i32, ptr %p, i64 %i
  store i32 1, ptr %elt, align 4
  %i.next = add i64 %i, 1
  %more = icmp ult i64 %i.next, %len
  br i1 %more, label %fill, label %check

check:
  %last = getelementptr inbounds i32, ptr %p, i64 %n
  %v = load i32, ptr %last, align 4
  %ok = icmp eq i32 %v, 1
  call void @__CPROVER_assert(i1 %ok, ptr null)
  br label %done

done:
  ret i32 0
}
