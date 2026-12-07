; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "extern_weak symbols outside the --entry cone still translate"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--entry", "main"]
; ---

@weak_sym = extern_weak global i32
declare extern_weak void @weak_fn()

define i1 @unreachable() {
  %sym = icmp ne ptr @weak_sym, null
  %fn = icmp ne ptr @weak_fn, null
  %both = and i1 %sym, %fn
  ret i1 %both
}

define i32 @main() {
  ret i32 0
}
