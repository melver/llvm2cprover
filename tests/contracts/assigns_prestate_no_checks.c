// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "contract replacement havocs the pre-state pointee of a havocked pointer"
// expected = "VERIFICATION FAILED"
// entry = "caller"
// translator_flags = ["--replace-with-contract", "target"]
// cbmc_flags = ["--no-standard-checks"]
// ---

extern void __CPROVER_assert(_Bool, const char*);
extern void *__llvm2cprover_object_upto(void *, __SIZE_TYPE__);

struct S {
  int* ptr;
};

int target(struct S* p) {
  int* old = p->ptr;
  p->ptr = 0;
  *old = 5;
  return 0;
}

int** assigns_ptr(struct S* p) { return __llvm2cprover_object_upto(&p->ptr, sizeof p->ptr); }

int* assigns_pointee(struct S* p) { return __llvm2cprover_object_upto(p->ptr, sizeof *p->ptr); }

_Bool ensures_target(struct S* p, int result) { return p->ptr == 0 && result == 0; }

int caller(void) {
  int x = 0;
  struct S s = {&x};
  target(&s);
  __CPROVER_assert(x == 0, "target may write x through the pre-state pointer");
  return 0;
}
