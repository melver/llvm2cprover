// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors
//
// ---
// description = "a C++20 generator coroutine, split from its llvm.coro.* intrinsics by --pre-passes"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// clang_flags = ["-Xclang", "-disable-llvm-passes"]
// translator_flags = ["--pre-passes", "coro-early,cgscc(coro-split),coro-cleanup"]
// cbmc_flags = ["--no-malloc-may-fail"]
// esbmc_skip = "ESBMC does not finish within minutes on the frame dispatch"
// ---
//
// Clang's own pipeline (even at -O0) already splits coroutines; disabling it
// leaves the intrinsics, which LLVM's coroutine passes lower to a heap frame
// and resume/destroy functions dispatched through it.

#include <coroutine>
#include <cstdlib>

extern "C" void __CPROVER_assert(bool, const char*);

struct Generator {
  struct promise_type {
    int value = 0;
    Generator get_return_object() {
      return Generator{std::coroutine_handle<promise_type>::from_promise(*this)};
    }
    std::suspend_always initial_suspend() noexcept { return {}; }
    std::suspend_always final_suspend() noexcept { return {}; }
    std::suspend_always yield_value(int v) noexcept {
      value = v;
      return {};
    }
    void return_void() noexcept {}
    void unhandled_exception() noexcept {}
    // Keep the frame on the modeled allocator.
    static void* operator new(std::size_t size) { return std::malloc(size); }
    static void operator delete(void* frame) { std::free(frame); }
  };

  std::coroutine_handle<promise_type> handle;
  ~Generator() { handle.destroy(); }
  bool next() {
    handle.resume();
    return !handle.done();
  }
  int value() const { return handle.promise().value; }
};

Generator squares(int n) {
  for (int i = 0; i < n; ++i) co_yield i * i;
}

int main() {
  Generator g = squares(3);
  int sum = 0, steps = 0;
  while (g.next()) {
    sum += g.value();
    ++steps;
  }
  __CPROVER_assert(steps == 3 && sum == 5, "coroutine yields 0, 1, 4");
  return 0;
}
