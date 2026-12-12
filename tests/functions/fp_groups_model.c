// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
// ---
// description = "--fp-groups: an indirect call to an undefined modeled function reaches its model"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// translator_flags = ["--entry", "main", "--fp-groups", "tests/functions/fp_groups_model.groups"]
// ---

extern void __CPROVER_assert(_Bool, const char*);

int touched;
int read_counter(int x);
int __model_read_counter(int x) {
  touched = 1;
  return x + 1;
}
int (*volatile fp)(int) = read_counter;

int main(void) {
  int r = fp(1);
  __CPROVER_assert(touched && r == 2, "indirect call reaches the model");
  return 0;
}
