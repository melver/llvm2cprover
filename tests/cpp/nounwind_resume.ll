; ---
; description = "resume out of a nounwind function fails a property"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; LLVM makes unwinding out of a `nounwind` function undefined behavior; callers of it skip the
; in-flight check, so the `resume` itself must fail.
@_ZTIi = external constant ptr

declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)
declare i32 @__gxx_personality_v0(...)

define void @thrower() noinline {
  %e = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %e
  call void @__cxa_throw(ptr %e, ptr @_ZTIi, ptr null)
  unreachable
}

define void @caller() noinline nounwind personality ptr @__gxx_personality_v0 {
entry:
  invoke void @thrower()
          to label %done unwind label %cleanup

done:
  ret void

cleanup:
  %lp = landingpad { ptr, i32 }
          cleanup
  resume { ptr, i32 } %lp
}

define i32 @main() {
  call void @caller()
  ret i32 0
}
