; ---
; description = "Violated poison flags on i1 and <N x i1> lanes are poison (nondet)"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; As in poison_flags.ll, the assertion fails only if every identical pair can disagree at once.
; `i1` lowers to `c_bool`, whose `true` is -1 in the signed view.

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %or.a = or disjoint i1 true, true
  %or.b = or disjoint i1 true, true
  %d0 = icmp ne i1 %or.a, %or.b
  %tnuw.a = trunc nuw i8 2 to i1
  %tnuw.b = trunc nuw i8 2 to i1
  %d1 = icmp ne i1 %tnuw.a, %tnuw.b
  %tnsw.a = trunc nsw i8 1 to i1
  %tnsw.b = trunc nsw i8 1 to i1
  %d2 = icmp ne i1 %tnsw.a, %tnsw.b
  %zext.a = zext nneg i1 true to i8
  %zext.b = zext nneg i1 true to i8
  %d3 = icmp ne i8 %zext.a, %zext.b
  %ss.a = icmp samesign ult i1 true, false
  %ss.b = icmp samesign ult i1 true, false
  %d4 = icmp ne i1 %ss.a, %ss.b
  %vor.a = or disjoint <2 x i1> <i1 true, i1 true>, <i1 false, i1 true>
  %vor.b = or disjoint <2 x i1> <i1 true, i1 true>, <i1 false, i1 true>
  %vor.a1 = extractelement <2 x i1> %vor.a, i64 1
  %vor.b1 = extractelement <2 x i1> %vor.b, i64 1
  %d5 = icmp ne i1 %vor.a1, %vor.b1
  %vtr.a = trunc nsw <2 x i8> <i8 -1, i8 1> to <2 x i1>
  %vtr.b = trunc nsw <2 x i8> <i8 -1, i8 1> to <2 x i1>
  %vtr.a1 = extractelement <2 x i1> %vtr.a, i64 1
  %vtr.b1 = extractelement <2 x i1> %vtr.b, i64 1
  %d6 = icmp ne i1 %vtr.a1, %vtr.b1
  %vz.a = zext nneg <2 x i1> <i1 false, i1 true> to <2 x i8>
  %vz.b = zext nneg <2 x i1> <i1 false, i1 true> to <2 x i8>
  %vz.a1 = extractelement <2 x i8> %vz.a, i64 1
  %vz.b1 = extractelement <2 x i8> %vz.b, i64 1
  %d7 = icmp ne i8 %vz.a1, %vz.b1
  %all.0 = and i1 %d0, %d1
  %all.1 = and i1 %all.0, %d2
  %all.2 = and i1 %all.1, %d3
  %all.3 = and i1 %all.2, %d4
  %all.4 = and i1 %all.3, %d5
  %all.5 = and i1 %all.4, %d6
  %all = and i1 %all.5, %d7
  %ok = xor i1 %all, true
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
