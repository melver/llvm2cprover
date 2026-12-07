; ---
; description = "invoke of __cxa_throw unwinds to its local handler"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; `try { throw 1; } catch (...) {}`: the code after the handler is reachable.
@_ZTIi = external constant ptr
@.msg = private constant [14 x i8] c"after handler\00"

declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)
declare ptr @__cxa_begin_catch(ptr)
declare void @__cxa_end_catch()
declare i32 @__gxx_personality_v0(...)
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() personality ptr @__gxx_personality_v0 {
  %e = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %e
  invoke void @__cxa_throw(ptr %e, ptr @_ZTIi, ptr null) to label %unr unwind label %lp
unr:
  unreachable
lp:
  %l = landingpad { ptr, i32 } catch ptr null
  %p = extractvalue { ptr, i32 } %l, 0
  %c = call ptr @__cxa_begin_catch(ptr %p)
  call void @__cxa_end_catch()
  call void @__CPROVER_assert(i1 false, ptr @.msg)
  ret i32 0
}
