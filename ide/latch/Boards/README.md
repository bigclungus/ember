# Board library

[Tang Nano 20K.json](Tang%20Nano%2020K.json) is an optional, editable profile for the Sipeed Tang Nano 20K. The IDE bundles this profile. A saved profile of the same name takes precedence in the board picker.

The data covers the clock, six LEDs, two buttons and UART. It is a partial list. Check your board revision, wiring, polarity and bank voltages. A pin label is a reminder, and a profile template is only applied when you explicitly request name matching.

| Board connection | Pin | Name for optional matching | Reference |
| --- | --- | --- | --- |
| Clock at 27 MHz | 4 | clk | [Sipeed board reference](https://wiki.sipeed.com/hardware/en/tang/tang-nano-20k/nano-20k.html) and [LED constraints](https://github.com/sipeed/TangNano-20K-example/blob/main/led/flow_led/src/flow_led.cst) |
| LEDs 0–5 | 15–20 | leds[0] through leds[5] | [Sipeed LED constraints](https://github.com/sipeed/TangNano-20K-example/blob/main/led/blink_leds/src/blink_leds.cst) |
| Push buttons | 88, 87 | rst, key | [Sipeed button mapping](https://github.com/sipeed/TangNano-20K-example/blob/main/nestang/src/nestang.cst) and [Apicula constraints](https://github.com/YosysHQ/apicula/blob/master/examples/tangnano20k.cst) |
| UART TX and RX | 69, 70 | uart_tx, uart_rx | [Sipeed UART constraints](https://github.com/sipeed/TangNano-20K-example/blob/main/uart/src/top.cst) |

## Bring your own board

1. Select the package under Hardware → Setup, and enter a target frequency. Under Board, label any package pins you want to reuse.
2. In Pins, import a Gowin CST file, paste constraints, or assign pins and I/O standards with the table.
3. In Board, choose **Save as…**. Enter a new name to make a copy. Existing library profiles require confirmation before replacement.
4. In another project, select the profile from the board picker. **Apply matching names** fills unassigned ports using the profile’s saved CST. For a different port name, choose the labeled pin in the table and check its I/O standard.

Board JSON uses a name, supported device part, positive clock_mhz, optional notes, labels keyed by physical pin number, and an optional cst string. Use **Import JSON…** to load a file and **Save as…** to keep it in the library. Use the folder button to access your saved profiles. Projects keep independent settings when you update a profile.
