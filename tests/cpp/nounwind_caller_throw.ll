; ---
; description = "An exception unwinding out of a nounwind function fails a property"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; LLVM makes unwinding out of a `nounwind` function undefined behavior.
@_ZTIi = external constant ptr

declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)

define void @thrower() noinline {
  %e = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %e
  call void @__cxa_throw(ptr %e, ptr @_ZTIi, ptr null)
  unreachable
}

define void @caller() noinline nounwind {
  call void @thrower()
  ret void
}

define i32 @main() {
  call void @caller()
  ret i32 0
}
