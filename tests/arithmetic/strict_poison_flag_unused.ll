; ---
; description = "--strict=poison-flags is stricter than LLVM: it rejects a violated nneg flag whose poison a select discards"
; expected = "VERIFICATION FAILED"
; entry = "main"
; translator_flags = ["--strict", "poison-flags"]
; ---
;
; The same module as poison_flag_unused.ll, which verifies without --strict.

declare i32 @__CPROVER_nondet_int()
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %x = call i32 @__CPROVER_nondet_int()
  %neg = icmp slt i32 %x, 0
  %zext = zext nneg i32 %x to i64
  %r = select i1 %neg, i64 0, i64 %zext
  %ok = icmp sle i64 %r, 2147483647
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
