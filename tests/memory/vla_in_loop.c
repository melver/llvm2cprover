// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "a VLA in a loop body is scoped by the stacksave Clang emits in that loop"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// esbmc_skip = "ESBMC does not bound this loop without --unwind"
// ---

#include <assert.h>

unsigned nondet_unsigned(void);

int main(void) {
  unsigned n = nondet_unsigned();
  if (n == 0 || n > 4)
    return 0;
  int sum = 0;
  for (int i = 0; i < 3; i++) {
    int a[n];
    a[n - 1] = i;
    sum += a[n - 1];
  }
  assert(sum == 3);
  return 0;
}
