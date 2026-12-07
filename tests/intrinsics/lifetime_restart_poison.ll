; ---
; description = "llvm.lifetime.start makes the alloca's contents poison again, so a value stored before an earlier lifetime.end is gone"
; expected = "VERIFICATION FAILED"
; entry = "main"
; cbmc_flags = ["--unwind", "3"]
; ---

declare void @__CPROVER_assert(i1, ptr)
declare void @llvm.lifetime.start.p0(ptr)
declare void @llvm.lifetime.end.p0(ptr)

define i32 @main() {
entry:
  %v = alloca i32
  br label %loop

loop:
  %i = phi i32 [0, %entry], [1, %init]
  call void @llvm.lifetime.start.p0(ptr %v)
  %first = icmp eq i32 %i, 0
  br i1 %first, label %init, label %read

init:
  store i32 7, ptr %v
  call void @llvm.lifetime.end.p0(ptr %v)
  br label %loop

read:
  %x = load i32, ptr %v
  call void @llvm.lifetime.end.p0(ptr %v)
  %ok = icmp eq i32 %x, 7
  call void @__CPROVER_assert(i1 %ok, ptr null)
  ret i32 0
}
