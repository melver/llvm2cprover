; ---
; description = "An exception unwinding through a nounwind call site fails a property"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; LLVM makes unwinding through a `nounwind` call site undefined behavior even when the callee
; may unwind, e.g. C code calling C++ that throws.
@_ZTIi = external constant ptr

declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)

define void @thrower() noinline {
  %e = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %e
  call void @__cxa_throw(ptr %e, ptr @_ZTIi, ptr null)
  unreachable
}

define void @caller() noinline {
  call void @thrower() nounwind
  ret void
}

define i32 @main() {
  call void @caller()
  ret i32 0
}
