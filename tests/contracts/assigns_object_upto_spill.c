// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
// ---
// description = "an -O0 assigns helper keeps its __llvm2cprover_object_upto size through a local variable and several returns"
// expected = "VERIFICATION FAILED"
// entry = "caller"
// translator_flags = ["--replace-with-contract", "target"]
// ---

extern void __CPROVER_assert(_Bool, const char*);
extern void *__llvm2cprover_object_upto(void *, __SIZE_TYPE__);

struct S {
  int a;
  long b;
};

int target(struct S* s, int c) {
  s->a = 1;
  s->b = 2;
  return c;
}

// Both helpers spill through -O0 stack slots: a local variable, and Clang's return slot.
int* assigns_a(struct S* s, int c) {
  int* frame = __llvm2cprover_object_upto(&s->a, sizeof s->a);
  (void)c;
  return frame;
}

long* assigns_b(struct S* s, int c) {
  if (c)
    return __llvm2cprover_object_upto(&s->b, sizeof s->b);
  return __llvm2cprover_object_upto(&s->b, sizeof s->b);
}

// A one-byte frame on `b` could not turn -1 into 2, so `ensures` would be unsatisfiable and the
// assertion vacuously true.
_Bool ensures_target(struct S* s, int c, int result) { return s->b == 2 && result == c; }

int caller(void) {
  struct S s = {0, -1};
  target(&s, 1);
  __CPROVER_assert(s.b == -1, "target writes b");
  return 0;
}
