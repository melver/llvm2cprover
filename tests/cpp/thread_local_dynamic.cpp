// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "a dynamically initialized C++ thread_local goes through its TLS wrapper"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// ---

extern "C" void __CPROVER_assert(bool, const char*);

static int calls = 0;
int init() { return 40 + ++calls; }

thread_local int value = init();

int main() {
  int first = value;
  value += 1;
  __CPROVER_assert(first == 41 && value == 42 && calls == 1, "initialized once per thread");
  return 0;
}
