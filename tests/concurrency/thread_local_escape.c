// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "a pointer to one thread's _Thread_local copy reaches that copy from another thread"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// clang_flags = ["-pthread"]
// cbmc_flags = ["--no-standard-checks"]
// esbmc_skip = "ESBMC has no pthread models for CBMC binaries"
// todo = "known CBMC bug (6.6.0, 6.11.0): a spawned thread initializes its thread-locals without a shared write, so one whose address is taken reads nondet there"
// ---

#include <pthread.h>

extern void __CPROVER_assert(_Bool cond, const char* message);

static _Thread_local int counter;

static void* worker(void* arg) {
  *(int*)arg = 7;
  __CPROVER_assert(counter == 0, "the thread's own copy is distinct");
  return 0;
}

int main(void) {
  pthread_t thread;
  pthread_create(&thread, 0, worker, &counter);
  pthread_join(thread, 0);
  __CPROVER_assert(counter == 7, "write through the escaped pointer hits main's copy");
  return 0;
}
