__alloc:
mov b, a
__alloc_bytes:
push s
disableint
push d
push e
push b
cmp a, 0
je __zero
cmp a, ${limit}
jge __oom
add a, 11
shr a, 2
shl a, 2
mov b, __heap
__scan:
cmp b, ${limit}
jge __oom
mov c, [b]
mov d, [b + 4]
cmp d, 0
jne __next
cmp c, a
jge __fit
__next:
add b, c
jmp __scan
__fit:
sub c, a
cmp c, 12
jlt __use
mov e, b
add e, a
mov [e], c
mov [e + 4], d
mov [b], a
__use:
mov d, 1
mov [b + 4], d
mov a, b
add a, 8
pop b
jmp __done
__free:
push s
disableint
push d
push e
cmp a, 0
je __done
mov b, __heap
mov d, 0
__find:
cmp b, ${limit}
jge __bad_free
mov c, b
add c, 8
cmp a, c
je __found
mov d, b
mov c, [b]
add b, c
jmp __find
__found:
mov c, [b + 4]
cmp c, 1
jne __bad_free
mov c, 0
mov [b + 4], c
cmp d, 0
je __merge_right
mov c, [d + 4]
cmp c, 0
jne __merge_right
mov c, [d]
mov e, [b]
add c, e
mov [d], c
mov b, d
__merge_right:
mov c, [b]
mov d, b
add d, c
cmp d, ${limit}
jge __done
mov e, [d + 4]
cmp e, 0
jne __done
mov e, [d]
add c, e
mov [b], c
__done:
pop e
pop d
pop s
ret
