; ---
; description = "exact/disjoint/nneg/trunc nuw nsw/samesign results are exact when the flag holds"
; expected = "VERIFICATION SUCCESSFUL"
; entry = "main"
; ---
;
; Violated flags give poison (see poison_flags.ll); everything else must stay exact, including
; flag boundaries, i1 lanes, and poison a select discards. An i1 poison value is still 0 or 1.

declare i32 @__CPROVER_nondet_int()
declare void @__CPROVER_assume(i1)
declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %udiv = udiv exact i32 8, 2
  %ok0 = icmp eq i32 %udiv, 4
  call void @__CPROVER_assert(i1 %ok0, ptr null)
  %sdiv = sdiv exact i32 -8, 2
  %ok1 = icmp eq i32 %sdiv, -4
  call void @__CPROVER_assert(i1 %ok1, ptr null)
  %lshr = lshr exact i8 -128, 7
  %ok2 = icmp eq i8 %lshr, 1
  call void @__CPROVER_assert(i1 %ok2, ptr null)
  %ashr = ashr exact i8 -128, 7
  %ok3 = icmp eq i8 %ashr, -1
  call void @__CPROVER_assert(i1 %ok3, ptr null)
  %or = or disjoint i32 1, 2
  %ok4 = icmp eq i32 %or, 3
  call void @__CPROVER_assert(i1 %ok4, ptr null)
  %zext = zext nneg i8 127 to i32
  %ok5 = icmp eq i32 %zext, 127
  call void @__CPROVER_assert(i1 %ok5, ptr null)
  %uitofp = uitofp nneg i8 3 to float
  %ok6 = fcmp oeq float %uitofp, 3.0
  call void @__CPROVER_assert(i1 %ok6, ptr null)
  %tnuw = trunc nuw i32 255 to i8
  %ok7 = icmp eq i8 %tnuw, -1
  call void @__CPROVER_assert(i1 %ok7, ptr null)
  %tnsw = trunc nuw nsw i32 127 to i8
  %ok8 = icmp eq i8 %tnsw, 127
  call void @__CPROVER_assert(i1 %ok8, ptr null)
  %tnsw.min = trunc nsw i32 -128 to i8
  %ok9 = icmp eq i8 %tnsw.min, -128
  call void @__CPROVER_assert(i1 %ok9, ptr null)
  %ss = icmp samesign ult i32 -2, -1
  call void @__CPROVER_assert(i1 %ss, ptr null)
  %ss.pos = icmp samesign sgt i32 2, 0
  call void @__CPROVER_assert(i1 %ss.pos, ptr null)
  %lshr.wide = lshr exact i32 1, 0
  %ok10 = icmp eq i32 %lshr.wide, 1
  call void @__CPROVER_assert(i1 %ok10, ptr null)

  %vdiv = udiv exact <2 x i32> <i32 4, i32 6>, splat (i32 2)
  %vdiv1 = extractelement <2 x i32> %vdiv, i64 1
  %ok11 = icmp eq i32 %vdiv1, 3
  call void @__CPROVER_assert(i1 %ok11, ptr null)
  %vsh = ashr exact <2 x i8> <i8 -4, i8 8>, <i8 2, i8 3>
  %vsh0 = extractelement <2 x i8> %vsh, i64 0
  %ok12 = icmp eq i8 %vsh0, -1
  call void @__CPROVER_assert(i1 %ok12, ptr null)

  ; i1 lanes: `true` is 1 unsigned and -1 signed.
  %b.or = or disjoint i1 true, false
  call void @__CPROVER_assert(i1 %b.or, ptr null)
  %b.tnuw = trunc nuw i8 1 to i1
  call void @__CPROVER_assert(i1 %b.tnuw, ptr null)
  %b.tnsw = trunc nsw i8 -1 to i1
  call void @__CPROVER_assert(i1 %b.tnsw, ptr null)
  %b.zext = zext nneg i1 false to i8
  %ok13 = icmp eq i8 %b.zext, 0
  call void @__CPROVER_assert(i1 %ok13, ptr null)
  %b.ss = icmp samesign eq i1 true, true
  call void @__CPROVER_assert(i1 %b.ss, ptr null)
  %b.udiv = udiv exact i1 true, true
  call void @__CPROVER_assert(i1 %b.udiv, ptr null)
  %b.lshr = lshr exact i1 true, false
  call void @__CPROVER_assert(i1 %b.lshr, ptr null)
  %bv.or = or disjoint <2 x i1> <i1 true, i1 false>, <i1 false, i1 true>
  %bv.or1 = extractelement <2 x i1> %bv.or, i64 1
  call void @__CPROVER_assert(i1 %bv.or1, ptr null)
  %bv.tr = trunc nuw <2 x i8> <i8 0, i8 1> to <2 x i1>
  %bv.tr1 = extractelement <2 x i1> %bv.tr, i64 1
  call void @__CPROVER_assert(i1 %bv.tr1, ptr null)
  ; An i1 poison value is still 0 or 1 when widened.
  %b.poison = trunc nuw i8 2 to i1
  %b.frozen = freeze i1 %b.poison
  %b.wide = zext i1 %b.frozen to i8
  %ok18 = icmp ule i8 %b.wide, 1
  call void @__CPROVER_assert(i1 %ok18, ptr null)

  ; Symbolic operands where the flag holds.
  %x = call i32 @__CPROVER_nondet_int()
  %low = and i32 %x, 3
  %aligned = icmp eq i32 %low, 0
  call void @__CPROVER_assume(i1 %aligned)
  %q = sdiv exact i32 %x, 4
  %back = mul i32 %q, 4
  %ok14 = icmp eq i32 %back, %x
  call void @__CPROVER_assert(i1 %ok14, ptr null)
  %s = ashr exact i32 %x, 2
  %ok15 = icmp eq i32 %s, %q
  call void @__CPROVER_assert(i1 %ok15, ptr null)
  %p = or disjoint i32 %x, 3
  %sum = add i32 %x, 3
  %ok16 = icmp eq i32 %p, %sum
  call void @__CPROVER_assert(i1 %ok16, ptr null)

  ; Poison that a select discards does not matter.
  %t = trunc nuw i32 %x to i8
  %small = icmp ult i32 %x, 256
  %r = select i1 %small, i8 %t, i8 0
  %rz = zext i8 %r to i32
  %expect = select i1 %small, i32 %x, i32 0
  %ok17 = icmp eq i32 %rz, %expect
  call void @__CPROVER_assert(i1 %ok17, ptr null)
  ret i32 0
}
