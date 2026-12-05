// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "a VLA is dead after its scope, whose -O0 stackrestore reloads the saved pointer"
// expected = "VERIFICATION FAILED"
// entry = "main"
// ---

unsigned nondet_unsigned(void);

static int read(const int *p) { return *p; }

int main(void) {
  unsigned n = nondet_unsigned();
  if (n == 0 || n > 4)
    return 0;
  int *p;
  {
    int a[n];
    a[0] = 1;
    p = a;
  }
  return read(p);
}
