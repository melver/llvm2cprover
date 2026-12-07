; ---
; description = "An invoke inside a catch handler returns normally when its callee does not throw"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; The caught exception is no longer in flight, so `invoke @h` takes its normal edge.
@_ZTIi = external constant ptr
@.msg = private constant [13 x i8] c"h returned 5\00"

declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)
declare ptr @__cxa_begin_catch(ptr)
declare void @__cxa_end_catch()
declare i32 @__gxx_personality_v0(...)
declare void @__CPROVER_assert(i1, ptr)

define void @thrower() noinline {
  %e = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %e
  call void @__cxa_throw(ptr %e, ptr @_ZTIi, ptr null)
  unreachable
}

define i32 @h(i32 %x) noinline {
  ret i32 5
}

define i32 @main() personality ptr @__gxx_personality_v0 {
  invoke void @thrower() to label %done unwind label %lp
lp:
  %l = landingpad { ptr, i32 } catch ptr null
  %p = extractvalue { ptr, i32 } %l, 0
  %c = call ptr @__cxa_begin_catch(ptr %p)
  %r = invoke i32 @h(i32 0) to label %ok unwind label %cleanup
ok:
  call void @__cxa_end_catch()
  %ne = icmp ne i32 %r, 5
  call void @__CPROVER_assert(i1 %ne, ptr @.msg)
  br label %done
cleanup:
  %l2 = landingpad { ptr, i32 } cleanup
  call void @__cxa_end_catch()
  resume { ptr, i32 } %l2
done:
  ret i32 0
}
