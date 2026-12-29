// Shared by the desktop and browser hardware menus.
export const asmExample = `jmp start
@asm:data 0, keyIRQ

start:
  mov a, 1
  mov [0xE0008], a
  enableint
wait: wfi
  jmp wait

keyIRQ:
  push a
  mov a, [0xE0000]
  and a, 511
  cmp a, 4
  jlt done
  cmp a, 29
  jgt done
  add a, 61
  mov [0xE1010], a
done:
  pop a
  iret`;
