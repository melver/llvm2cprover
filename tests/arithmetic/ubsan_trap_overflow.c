// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "UBSan in trap mode reports the signed overflow that nsw makes poison"
// expected = "VERIFICATION FAILED"
// entry = "main"
// clang_flags = ["-fsanitize=signed-integer-overflow", "-fsanitize-trap=all"]
// ---

int nondet_int(void);

int main(void) {
  int x = nondet_int();
  return x + 1;
}
