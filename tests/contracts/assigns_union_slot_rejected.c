// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
// ---
// expected = "TRANSLATION FAILED"
// description = "a pointer reloaded from a union that also holds an integer takes no frame size from its pointer store"
// ---

extern void *__llvm2cprover_object_upto(void *, __SIZE_TYPE__);

int target(int *p, long b) { return b ? *p : 0; }

int *assigns_target(int *p, long b) {
  union {
    long l;
    int *q;
  } u;
  u.q = __llvm2cprover_object_upto(p, sizeof *p);
  if (b)
    u.l = b;
  return u.q;
}
