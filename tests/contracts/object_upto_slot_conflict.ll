; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
; ---
; expected = "TRANSLATION FAILED"
; description = "a stack slot storing frames of 4 and 8 bytes fails closed in any block order"
; ---

declare ptr @__llvm2cprover_object_upto(ptr, i64)

define i32 @target(ptr %a, ptr %b, i1 %c) {
entry:
  ret i32 0
}

; `retblock` comes before `else`, so the reload first sees only the 4-byte frame; the conflict
; that `else` adds later must still reach the return.
define ptr @assigns_target(ptr %a, ptr %b, i1 %c) {
entry:
  %slot = alloca ptr
  br i1 %c, label %then, label %else

then:
  %f4 = call ptr @__llvm2cprover_object_upto(ptr %a, i64 4)
  store ptr %f4, ptr %slot
  br label %retblock

retblock:
  %r = load ptr, ptr %slot
  ret ptr %r

else:
  %f8 = call ptr @__llvm2cprover_object_upto(ptr %b, i64 8)
  store ptr %f8, ptr %slot
  br label %retblock
}
