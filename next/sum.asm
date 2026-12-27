; Sum 5 + 4 + 3 + 2 + 1 at address 100
@pp:define count, 5
mov a, %count
mov b, 0
loop:
  add b, a
  sub a, 1
  cmp a, 0
  jgt loop
mov [100], b
halt
