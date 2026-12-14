// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
// ---
// expected = "TRANSLATION FAILED"
// description = "a __llvm2cprover_object_upto size wider than size_t fails closed instead of truncating"
// clang_flags = ["--target=i386-unknown-linux-gnu"]
// ---

// `size_t` is 32 bits here: a 64-bit size would truncate to a 4-byte frame.
extern void *__llvm2cprover_object_upto(void *, unsigned long long);

int target(int *p) { return *p; }

int *assigns_target(int *p) { return __llvm2cprover_object_upto(p, 0x100000004ULL); }
