; ---
; description = "--strict=poison-flags: flags that hold for every input pass their assertions and keep exact results"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--strict", "poison-flags"]
; ---

declare i32 @__CPROVER_nondet_int()
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %x = call i32 @__CPROVER_nondet_int()
  %y = call i32 @__CPROVER_nondet_int()
  %m = shl i32 %y, 2
  %udiv = udiv exact i32 %m, 4
  %udiv.ref = lshr i32 %m, 2
  %ok0 = icmp eq i32 %udiv, %udiv.ref
  call void @__CPROVER_assert(i1 %ok0, ptr null)
  %sdiv = sdiv exact i32 %m, 4
  %sdiv.ref = ashr i32 %m, 2
  %ok1 = icmp eq i32 %sdiv, %sdiv.ref
  call void @__CPROVER_assert(i1 %ok1, ptr null)
  %lshr = lshr exact i32 %m, 2
  %ok2 = icmp eq i32 %lshr, %udiv.ref
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  %ashr = ashr exact i32 %m, 2
  %ok3 = icmp eq i32 %ashr, %sdiv.ref
  call void @__CPROVER_assert(i1 %ok3, ptr null)
  %hi = and i32 %x, -16
  %lo = and i32 %y, 15
  %or = or disjoint i32 %hi, %lo
  %or.ref = add i32 %hi, %lo
  %ok4 = icmp eq i32 %or, %or.ref
  call void @__CPROVER_assert(i1 %ok4, ptr null)
  %b = and i32 %x, 127
  %b8 = trunc nuw nsw i32 %b to i8
  %zext = zext nneg i8 %b8 to i32
  %ok5 = icmp eq i32 %zext, %b
  call void @__CPROVER_assert(i1 %ok5, ptr null)
  %uitofp = uitofp nneg i8 %b8 to float
  %uitofp.ref = sitofp i8 %b8 to float
  %ok6 = fcmp oeq float %uitofp, %uitofp.ref
  call void @__CPROVER_assert(i1 %ok6, ptr null)
  %s8 = trunc i32 %x to i8
  %s = sext i8 %s8 to i32
  %tnsw = trunc nsw i32 %s to i8
  %ok7 = icmp eq i8 %tnsw, %s8
  call void @__CPROVER_assert(i1 %ok7, ptr null)
  %p = and i32 %x, 2147483647
  %q = and i32 %y, 2147483647
  %ss = icmp samesign ult i32 %p, %q
  %ss.ref = icmp slt i32 %p, %q
  %ok8 = icmp eq i1 %ss, %ss.ref
  call void @__CPROVER_assert(i1 %ok8, ptr null)
  %v0 = insertelement <2 x i32> poison, i32 %m, i64 0
  %vm = shufflevector <2 x i32> %v0, <2 x i32> poison, <2 x i32> zeroinitializer
  %vshr = lshr exact <2 x i32> %vm, <i32 2, i32 1>
  %vshr1 = extractelement <2 x i32> %vshr, i64 1
  %vshr.ref = lshr i32 %m, 1
  %ok9 = icmp eq i32 %vshr1, %vshr.ref
  call void @__CPROVER_assert(i1 %ok9, ptr null)
  ret i32 0
}
