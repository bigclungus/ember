__div:
push d
push e
mov c, a
shr c, 31
mov d, 0
sub d, c
mov c, b
shr c, 31
mov e, 0
sub e, c
xor a, d
sub a, d
xor b, e
sub b, e
xor e, d
div a, b
xor a, e
sub a, e
pop e
pop d
ret
