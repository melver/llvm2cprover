; ---
; description = "A plain call that unwinds skips the rest of its caller, including after a plain call of __cxa_throw"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; @falls_through lacks the usual `unreachable` after the throw: its store must still be skipped.
@_ZTIi = external constant ptr
@flag = internal global i1 false
@flag2 = internal global i1 false
@caught = internal global i1 false
@.msg = private constant [11 x i8] c"skip store\00"
@.msg2 = private constant [19 x i8] c"caught, store skip\00"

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

define void @helper() noinline {
  call void @thrower()
  store i1 true, ptr @flag
  ret void
}

define void @falls_through() noinline {
  %e = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %e
  call void @__cxa_throw(ptr %e, ptr @_ZTIi, ptr null)
  store i1 true, ptr @flag2
  ret void
}

define i32 @main() personality ptr @__gxx_personality_v0 {
  invoke void @helper() to label %done unwind label %lp
lp:
  %l = landingpad { ptr, i32 } catch ptr null
  %p = extractvalue { ptr, i32 } %l, 0
  %c = call ptr @__cxa_begin_catch(ptr %p)
  call void @__cxa_end_catch()
  br label %done
done:
  %f = load i1, ptr @flag
  %nf = xor i1 %f, true
  call void @__CPROVER_assert(i1 %nf, ptr @.msg)
  invoke void @falls_through() to label %done2 unwind label %lp2
lp2:
  %l2 = landingpad { ptr, i32 } catch ptr null
  %p2 = extractvalue { ptr, i32 } %l2, 0
  %c2 = call ptr @__cxa_begin_catch(ptr %p2)
  store i1 true, ptr @caught
  call void @__cxa_end_catch()
  br label %done2
done2:
  %f2 = load i1, ptr @flag2
  %k = load i1, ptr @caught
  %nf2 = xor i1 %f2, true
  %ok = and i1 %k, %nf2
  call void @__CPROVER_assert(i1 %ok, ptr @.msg2)
  ret i32 0
}
