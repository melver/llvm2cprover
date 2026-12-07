// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "contract replacement evaluates every assigns helper before havocking"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "caller"
// translator_flags = ["--replace-with-contract", "target"]
// ---

extern void __CPROVER_assert(_Bool, const char*);

struct S {
  int* ptr;
};

int target(struct S* p) {
  int* old = p->ptr;
  p->ptr = 0;
  *old = 5;
  return 0;
}

int** assigns_ptr(struct S* p) { return &p->ptr + 0; }

int* assigns_pointee(struct S* p) { return p->ptr + 0; }

_Bool ensures_target(struct S* p, int result) { return p->ptr == 0 && result == 0; }

int caller(void) {
  int x = 0;
  struct S s = {&x};
  target(&s);
  return 0;
}
