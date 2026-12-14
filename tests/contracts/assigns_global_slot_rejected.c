// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
// ---
// expected = "TRANSLATION FAILED"
// description = "a pointer reloaded from a global takes no pointee from stores elsewhere, which miss its initializer"
// ---

struct Big {
  long a[8];
} big;
int small;
void* g_ptr = &big;

void unrelated(void) {
  small = 1;
  g_ptr = &small;
}

void target(void) { *(struct Big*)g_ptr = (struct Big){{1}}; }

// Typing the reloaded `g_ptr` from the store in `unrelated` would make a 4-byte frame for the
// 64-byte `big` it initially points to.
void* assigns_target(void) { return g_ptr; }
