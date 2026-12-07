; ---
; description = "Violated exact/disjoint/nneg/trunc nuw nsw/samesign flags are poison (nondet)"
; expected = "VERIFICATION FAILED"
; entry = "main"
; ---
;
; Each flag is violated by two identical instructions. The assertion fails only if every pair can
; disagree at once, so a single flag lowered to its concrete result keeps it from failing.

declare void @__CPROVER_assert(i1, ptr)

define i32 @main() {
entry:
  %udiv.a = udiv exact i32 7, 2
  %udiv.b = udiv exact i32 7, 2
  %d0 = icmp ne i32 %udiv.a, %udiv.b
  %sdiv.a = sdiv exact i32 -7, 2
  %sdiv.b = sdiv exact i32 -7, 2
  %d1 = icmp ne i32 %sdiv.a, %sdiv.b
  %lshr.a = lshr exact i32 5, 1
  %lshr.b = lshr exact i32 5, 1
  %d2 = icmp ne i32 %lshr.a, %lshr.b
  %ashr.a = ashr exact i32 -5, 1
  %ashr.b = ashr exact i32 -5, 1
  %d3 = icmp ne i32 %ashr.a, %ashr.b
  %or.a = or disjoint i32 3, 1
  %or.b = or disjoint i32 3, 1
  %d4 = icmp ne i32 %or.a, %or.b
  %zext.a = zext nneg i8 -1 to i32
  %zext.b = zext nneg i8 -1 to i32
  %d5 = icmp ne i32 %zext.a, %zext.b
  %uitofp.a = uitofp nneg i8 -1 to float
  %uitofp.b = uitofp nneg i8 -1 to float
  %d6 = fcmp une float %uitofp.a, %uitofp.b
  %tnuw.a = trunc nuw i32 256 to i8
  %tnuw.b = trunc nuw i32 256 to i8
  %d7 = icmp ne i8 %tnuw.a, %tnuw.b
  %tnsw.a = trunc nsw i32 128 to i8
  %tnsw.b = trunc nsw i32 128 to i8
  %d8 = icmp ne i8 %tnsw.a, %tnsw.b
  %ss.a = icmp samesign ult i32 -1, 1
  %ss.b = icmp samesign ult i32 -1, 1
  %d9 = icmp ne i1 %ss.a, %ss.b
  %vdiv.a = udiv exact <2 x i32> <i32 4, i32 5>, splat (i32 2)
  %vdiv.b = udiv exact <2 x i32> <i32 4, i32 5>, splat (i32 2)
  %vdiv.a1 = extractelement <2 x i32> %vdiv.a, i64 1
  %vdiv.b1 = extractelement <2 x i32> %vdiv.b, i64 1
  %d10 = icmp ne i32 %vdiv.a1, %vdiv.b1
  %vor.a = or disjoint <2 x i8> <i8 1, i8 6>, <i8 2, i8 4>
  %vor.b = or disjoint <2 x i8> <i8 1, i8 6>, <i8 2, i8 4>
  %vor.a1 = extractelement <2 x i8> %vor.a, i64 1
  %vor.b1 = extractelement <2 x i8> %vor.b, i64 1
  %d11 = icmp ne i8 %vor.a1, %vor.b1
  %vtr.a = trunc nuw <2 x i16> <i16 1, i16 300> to <2 x i8>
  %vtr.b = trunc nuw <2 x i16> <i16 1, i16 300> to <2 x i8>
  %vtr.a1 = extractelement <2 x i8> %vtr.a, i64 1
  %vtr.b1 = extractelement <2 x i8> %vtr.b, i64 1
  %d12 = icmp ne i8 %vtr.a1, %vtr.b1
  %vss.a = icmp samesign slt <2 x i8> <i8 1, i8 -1>, <i8 2, i8 1>
  %vss.b = icmp samesign slt <2 x i8> <i8 1, i8 -1>, <i8 2, i8 1>
  %vss.a1 = extractelement <2 x i1> %vss.a, i64 1
  %vss.b1 = extractelement <2 x i1> %vss.b, i64 1
  %d13 = icmp ne i1 %vss.a1, %vss.b1
  %all.0 = and i1 %d0, %d1
  %all.1 = and i1 %all.0, %d2
  %all.2 = and i1 %all.1, %d3
  %all.3 = and i1 %all.2, %d4
  %all.4 = and i1 %all.3, %d5
  %all.5 = and i1 %all.4, %d6
  %all.6 = and i1 %all.5, %d7
  %all.7 = and i1 %all.6, %d8
  %all.8 = and i1 %all.7, %d9
  %all.9 = and i1 %all.8, %d10
  %all.10 = and i1 %all.9, %d11
  %all.11 = and i1 %all.10, %d12
  %all = and i1 %all.11, %d13
  %ok = xor i1 %all, true
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
