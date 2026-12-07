; ---
; description = "icmp samesign on pointers fails closed"
; expected = "TRANSLATION FAILED"
; entry = "main"
; ---
;
; The flag compares the sign bits of the pointers' addresses, which are not modeled.

@a = global i32 0
@b = global i32 0

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %c = icmp samesign ult ptr @a, @b
  call void @__CPROVER_assert(i1 %c, ptr null)
  ret i32 0
}
