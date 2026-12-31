// Tang Nano 20K. 27 MHz, UART 115200 8N1. Flip bit 5 of each byte.
// Send "ember" and expect "EMBER". Only TX is driven.
module uart_probe(input wire clk, input wire uart_rx, output wire uart_tx);
  localparam integer PERIOD = 234;
  reg [1:0] sync = 2'b11;
  reg [8:0] countdown = 0;
  reg [3:0] bit_index = 0;
  reg [7:0] received = 0;
  reg [9:0] tx = 10'h3ff;
  reg [7:0] tx_ticks = 0;
  assign uart_tx = tx[0];

  always @(posedge clk) begin
    sync <= {sync[0],uart_rx};
    if (tx_ticks == 0) begin
      tx <= {1'b1,tx[9:1]};
      tx_ticks <= PERIOD-1;
    end else tx_ticks <= tx_ticks-1;

    if (bit_index == 0) begin
      if (!sync[1]) begin
        // Confirm the start bit near its midpoint.
        countdown <= PERIOD/2-1;
        bit_index <= 1;
      end
    end else if (countdown != 0) countdown <= countdown-1;
    else begin
      countdown <= PERIOD-1;
      bit_index <= bit_index+1;
      if (bit_index == 1) begin
        if (sync[1]) bit_index <= 0;
      end else if (bit_index <= 9) received <= {sync[1],received[7:1]};
      else begin
        bit_index <= 0;
        if (sync[1]) begin
          tx <= {1'b1,received ^ 8'h20,1'b0};
          tx_ticks <= PERIOD-1;
        end
      end
    end
  end
endmodule
