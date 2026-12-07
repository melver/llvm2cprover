; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 The llvm2cprover Authors
;
; ---
; description = "A Rust core panic defined in the module (as rustc -O1 emits assert_failed<T>) stays a failure"
; expected = "VERIFICATION FAILED"
; entry = "harness"
; ---

define void @_RINvNtCskADBYZwJmSU_4core9panicking13assert_failedNtCseYXcbt1bip0_3eq21SBM_EBO_(i8 %kind) {
entry:
  ret void
}

define void @harness() {
entry:
  call void @_RINvNtCskADBYZwJmSU_4core9panicking13assert_failedNtCseYXcbt1bip0_3eq21SBM_EBO_(i8 0)
  ret void
}
