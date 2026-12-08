; ---
; description = "--unsound=poison-flags drops every poison-generating flag and uses the plain result"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; translator_flags = ["--unsound=poison-flags"]
; ---
;
; Every flag is violated, so without --unsound each result is poison and its assertion fails (see
; poison_flags.ll and wrap_flags_poison.ll).

declare i32 @__CPROVER_nondet_int()
declare void @__CPROVER_assume(i1)
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %max = call i32 @__CPROVER_nondet_int()
  %is.max = icmp eq i32 %max, 2147483647
  call void @__CPROVER_assume(i1 %is.max)
  %add = add nsw nuw i32 %max, %max
  %ok0 = icmp eq i32 %add, -2
  call void @__CPROVER_assert(i1 %ok0, ptr null)
  %shl = shl nsw i32 %max, 1
  %ok1 = icmp eq i32 %shl, -2
  call void @__CPROVER_assert(i1 %ok1, ptr null)
  %udiv = udiv exact i32 %max, 2
  %ok2 = icmp eq i32 %udiv, 1073741823
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  %ashr = ashr exact i32 %max, 1
  %ok3 = icmp eq i32 %ashr, 1073741823
  call void @__CPROVER_assert(i1 %ok3, ptr null)
  %or = or disjoint i32 %max, 1
  %ok4 = icmp eq i32 %or, 2147483647
  call void @__CPROVER_assert(i1 %ok4, ptr null)
  %trunc = trunc nuw nsw i32 %max to i8
  %ok5 = icmp eq i8 %trunc, -1
  call void @__CPROVER_assert(i1 %ok5, ptr null)
  %zext = zext nneg i8 %trunc to i32
  %ok6 = icmp eq i32 %zext, 255
  call void @__CPROVER_assert(i1 %ok6, ptr null)
  %uitofp = uitofp nneg i8 %trunc to float
  %ok7 = fcmp oeq float %uitofp, 255.0
  call void @__CPROVER_assert(i1 %ok7, ptr null)
  %ss = icmp samesign ult i8 %trunc, 1
  %ok8 = xor i1 %ss, true
  call void @__CPROVER_assert(i1 %ok8, ptr null)
  %v0 = insertelement <2 x i32> poison, i32 %max, i64 0
  %vmax = shufflevector <2 x i32> %v0, <2 x i32> poison, <2 x i32> zeroinitializer
  %vadd = add nsw <2 x i32> %vmax, <i32 0, i32 1>
  %vadd1 = extractelement <2 x i32> %vadd, i64 1
  %ok9 = icmp eq i32 %vadd1, -2147483648
  call void @__CPROVER_assert(i1 %ok9, ptr null)
  ret i32 0
}
