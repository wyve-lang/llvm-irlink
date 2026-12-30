; Written with nothing of any one target: `putchar` and `main` are the same in all of them.
@text = private constant [18 x i8] c"hello from irlink\0A"

declare i32 @putchar(i32)

define i32 @main() {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %loop ]
  %p = getelementptr [18 x i8], ptr @text, i64 0, i64 %i
  %c = load i8, ptr %p
  %w = zext i8 %c to i32
  %r = call i32 @putchar(i32 %w)
  %next = add i64 %i, 1
  %more = icmp ult i64 %next, 18
  br i1 %more, label %loop, label %done
done:
  ret i32 7
}
