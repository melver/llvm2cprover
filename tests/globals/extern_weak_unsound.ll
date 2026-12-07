; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "--unsound=extern-weak assumes extern_weak symbols are linked"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--unsound=extern-weak"]
; ---

@weak_sym = extern_weak global i32
declare extern_weak void @weak_fn()
declare void @__CPROVER_assert(i1, ptr)

@.msg1 = private unnamed_addr constant [12 x i8] c"sym present\00"
@.msg2 = private unnamed_addr constant [11 x i8] c"fn present\00"

define i32 @main() {
  %sym = icmp ne ptr @weak_sym, null
  call void @__CPROVER_assert(i1 %sym, ptr @.msg1)
  %fn = icmp ne ptr @weak_fn, null
  call void @__CPROVER_assert(i1 %fn, ptr @.msg2)
  ret i32 0
}
