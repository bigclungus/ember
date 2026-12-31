module tb_uart_probe;
  bit clk = 0;
  bit rx = 1;
  wire tx;
  uart_probe dut(clk, rx, tx);
  always #5 clk = ~clk;

  initial begin
    logic [9:0] frame;
    logic [7:0] result;
    frame = {1'b1, 8'h65, 1'b0};
    #40;
    for (int i = 0; i < 10; i++) begin
      rx = frame[i];
      #2340;
    end
    assert (!tx) else $fatal(1, "No start bit");
    for (int i = 0; i < 8; i++) begin
      #2340;
      result[i] = tx;
    end
    #2340;
    assert (tx && result == 8'h45) else $fatal(1, "Expected E");
    $finish;
  end
endmodule
