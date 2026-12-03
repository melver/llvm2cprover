// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "each thread starts with its own _Thread_local copy at the initializer"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// clang_flags = ["-pthread"]
// cbmc_flags = ["--no-standard-checks"]
// esbmc_skip = "ESBMC has no pthread models for CBMC binaries"
// todo = "known CBMC bug (6.6.0, 6.11.0): a spawned thread initializes its thread-locals without a shared write, so one whose address is taken reads nondet there"
// ---

#include <pthread.h>

extern void __CPROVER_assert(_Bool cond, const char* message);

static _Thread_local int counter = 5;

static void* worker(void* arg) {
  (void)arg;
  __CPROVER_assert(counter == 5, "new thread sees the initializer, not main's copy");
  counter += 1;
  __CPROVER_assert(counter == 6, "thread updates its own copy");
  return 0;
}

int main(void) {
  counter = 10;
  pthread_t thread;
  pthread_create(&thread, 0, worker, 0);
  pthread_join(thread, 0);
  __CPROVER_assert(counter == 10, "main's copy is untouched by the thread");
  return 0;
}
