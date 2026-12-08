// ---
// description = "user-defined CBMC MMIO hooks run on dereferences, also when --entry prunes"
// expected = "VERIFICATION SUCCESSFUL"
// entry = "main"
// translator_flags = ["--entry", "main"]
// cbmc_flags = ["--no-standard-checks"]
// esbmc_skip = "ESBMC has no MMIO pass"
// ---

extern void __CPROVER_assert(_Bool cond, const char *message);

char __CPROVER_mm_io_r(void *a, unsigned s) {
  (void)s;
  return (long)a == 0x11 ? 2 : 0;
}

static char written;

void __CPROVER_mm_io_w(void *a, unsigned s, char value) {
  (void)s;
  if ((long)a == 0x10)
    written = value;
}

int main(void) {
  char *p = (char *)0x10;
  char z = p[1];
  __CPROVER_assert(z == 2, "reading 0x11");
  p[0] = 2;
  __CPROVER_assert(written == 2, "correct value written");
  return 0;
}
