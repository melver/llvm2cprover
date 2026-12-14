// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
// ---
// expected = "VERIFICATION SUCCESSFUL"
// description = "enforcement accepts a write inside a struct-field frame sized by __llvm2cprover_object_upto"
// translator_flags = ["--enforce-contract", "set_a"]
// ---

extern void *__llvm2cprover_object_upto(void *, __SIZE_TYPE__);

struct pair {
  int a;
  int b;
} value;

int set_a(void) {
  value.a = 1;
  return 0;
}

int *assigns_set_a(void) { return __llvm2cprover_object_upto(&value.a, sizeof value.a); }
