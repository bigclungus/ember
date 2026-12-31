`timescale 1ns/1ps
module tb_counter;
  logic clk = 0, rst = 1, en = 1;
  wire [3:0] count;
  counter dut (.*);

  always #5 clk = ~clk;

  initial begin
    #12 rst = 0;
    #30 en = 0;
    #20 begin
      assert (count == 3) else $fatal(1, "Enable failed");
      en = 1;
    end
    #38 assert (count == 7) else $fatal(1, "Count failed");
    #100 $finish;
  end
endmodule
