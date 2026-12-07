// ---
// description = "throw; in a catch-all rethrows to the outer handler"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// ---

extern "C" void __CPROVER_assert(bool cond, const char *message);
__attribute__((noinline)) void f() { throw 1; }
int main() {
  int r = 0;
  try {
    try { f(); } catch (...) { r = 1; throw; }
  } catch (...) { r += 10; }
  __CPROVER_assert(r == 11, "rethrow caught by outer");
  return 0;
}
