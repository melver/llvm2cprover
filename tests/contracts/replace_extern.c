// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "contract replacement synthesizes an external target wrapper"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// translator_flags = ["--replace-with-contract", "target"]
// ---

extern void __CPROVER_assert(_Bool, const char*);
extern void *__llvm2cprover_object_upto(void *, __SIZE_TYPE__);

extern int target(int* writable);

int* contract_assigns_target(int* writable) { return __llvm2cprover_object_upto(writable, sizeof *writable); }

_Bool contract_ensures_target(int* writable, int result) {
  (void)writable;
  return result == 7;
}

int main(void) {
  int writable = 0;
  int result = target(&writable);
  __CPROVER_assert(result == 7, "the external replacement assumes ensures");
  return 0;
}
