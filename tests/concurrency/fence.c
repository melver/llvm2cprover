// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "fences between relaxed atomics publish a message across threads"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// clang_flags = ["-pthread"]
// cbmc_flags = ["--no-standard-checks"]
// esbmc_skip = "ESBMC has no pthread models for CBMC binaries"
// ---
//
// CBMC's default memory model is sequentially consistent, where a fence orders
// nothing further: lowering it to a no-op is exact there.

#include <pthread.h>
#include <stdatomic.h>

extern void __CPROVER_assert(_Bool cond, const char* message);

static int data;
static atomic_int ready;

static void* producer(void* arg) {
  (void)arg;
  data = 42;
  atomic_thread_fence(memory_order_release);
  atomic_store_explicit(&ready, 1, memory_order_relaxed);
  return 0;
}

int main(void) {
  pthread_t thread;
  pthread_create(&thread, 0, producer, 0);
  if (atomic_load_explicit(&ready, memory_order_relaxed)) {
    atomic_thread_fence(memory_order_acquire);
    __CPROVER_assert(data == 42, "message visible after acquire fence");
  }
  atomic_thread_fence(memory_order_seq_cst);
  atomic_signal_fence(memory_order_seq_cst);
  pthread_join(thread, 0);
  __CPROVER_assert(data == 42, "joined producer published data");
  return 0;
}
