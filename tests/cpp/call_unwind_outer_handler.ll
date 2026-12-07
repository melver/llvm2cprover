; ---
; description = "An exception from a plain call reaches the outer handler, not a later local one"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; `helper` must not continue to its own try block: the outer handler's assertion is reachable.
@_ZTIi = external constant ptr
@.msg = private constant [14 x i8] c"outer handler\00"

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

define void @g() noinline {
  ret void
}

define void @helper() noinline personality ptr @__gxx_personality_v0 {
  call void @thrower()
  invoke void @g() to label %done unwind label %lp
lp:
  %l = landingpad { ptr, i32 } catch ptr null
  %p = extractvalue { ptr, i32 } %l, 0
  %c = call ptr @__cxa_begin_catch(ptr %p)
  call void @__cxa_end_catch()
  br label %done
done:
  ret void
}

define i32 @main() personality ptr @__gxx_personality_v0 {
  invoke void @helper() to label %done unwind label %lp
lp:
  %l = landingpad { ptr, i32 } catch ptr null
  %p = extractvalue { ptr, i32 } %l, 0
  %c = call ptr @__cxa_begin_catch(ptr %p)
  call void @__CPROVER_assert(i1 false, ptr @.msg)
  call void @__cxa_end_catch()
  br label %done
done:
  ret i32 0
}
