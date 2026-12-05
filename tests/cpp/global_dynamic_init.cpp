// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "C++ dynamic initialization of a global runs before main"
// expected = "VERIFICATION FAILED"
// entry = "main"
// esbmc_skip = "--esbmc rejects constructors, which ESBMC does not run"
// ---
//
// The initializer overwrites the zero static initialization; skipping it
// would hide the failing assertion.

#include <assert.h>

static int compute(int x) { return x + 1; }
int g = compute(41);

int main() {
  assert(g != 42);
  return 0;
}
