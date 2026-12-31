// Latch's compiled runner. Stimuli live in a separate deck so forcing a
// signal or changing the run length never requires relinking the model.
#include "VLatch.h"
#include "verilated_cov.h"
#include "verilated_vcd_c.h"
#include <algorithm>
#include <cstdint>
#include <fstream>
#include <iostream>
#include <map>
#include <string>

// The testbench's private DPI calls count executions, including multiple
// checks in a single delta cycle. No parsing of user output is needed.
struct Outcomes { uint64_t passed = 0, failed = 0; };
static std::map<int, Outcomes> outcomes;
extern "C" void latch_record_check(int id, int pass) {
    auto& item = outcomes[id];
    if (pass) ++item.passed;
    else ++item.failed;
}

static void drive(VLatch& dut, unsigned port, uint64_t value) {
    switch (port) {
        /* LATCH_PORTS */
        default: break;
    }
}

int main(int argc, char** argv) {
    VerilatedContext ctx;
    const bool testing = argc > 1 && std::string(argv[1]) == "+latch-test";
    if (testing) ctx.fatalOnError(false);
    ctx.commandArgs(testing ? 1 : argc, argv);
    ctx.threads(1);
#if VM_TRACE
    ctx.traceEverOn(true);
#endif
    VLatch dut{&ctx, ""};
    if (ctx.timeprecision() > -9) {
        std::cerr << "The design requires timeprecision of 1ns or finer.\n";
        return 2;
    }
    uint64_t ns = 1;
    for (int p = ctx.timeprecision(); p < -9; ++p) ns *= 10;

    std::ifstream deck("inputs.txt");
    uint64_t horizon = 0, at = 0, value = 0;
    unsigned port = 0, after = 0;
    if (!(deck >> horizon)) return 3;
    auto advance = [&]() {
        if (!(deck >> at >> after >> port >> value)) at = horizon + 1;
    };
    advance();

#if VM_TRACE
    VerilatedVcdC trace;
    dut.trace(&trace, 99);
    trace.open("latch-trace.vcd");
#endif
    const uint64_t end = horizon * ns;
    uint64_t now = 0;
    for (uint64_t steps = 0; ; ++steps) {
        if (steps > 2000000) {
            std::cerr << "Simulation exceeded two million events. Reduce the cycle count.\n";
            return 4;
        }
        ctx.time(now);
        while (at * ns == now && !after) {
            drive(dut, port, value);
            advance();
        }
        dut.eval_step();
        // Changes requested at the cursor take effect after a simultaneous
        // rising edge. Capture the final settled value at this timestamp.
        if (at * ns == now && !ctx.gotFinish()) {
            while (at * ns == now) {
                drive(dut, port, value);
                advance();
            }
            dut.eval_step();
        }
#if VM_TRACE
        // Dump before eval_end_step, which can consume the change set if
        // the user's testbench also calls $dumpvars.
        trace.dump(now);
#endif
        dut.eval_end_step();
        if (ctx.gotFinish() || now == end) break;
        uint64_t next = std::min(end, at * ns);
        if (dut.eventsPending()) next = std::min(next, dut.nextTimeSlot());
        now = next;
    }
    const bool pending = dut.eventsPending() && !ctx.gotFinish();
    dut.final();
#if VM_TRACE
    trace.close();
#endif
#if VM_COVERAGE
    ctx.coveragep()->write("lines.dat");
#endif
    if (testing) {
        std::ofstream results("test-results.txt");
        results << (ctx.gotError() ? "error" : pending ? "limit" :
                    ctx.gotFinish() ? "finish" : "idle") << '\n';
        for (auto& item : outcomes)
            results << item.first << ' ' << item.second.passed << ' '
                    << item.second.failed << '\n';
        return 0;
    }
    return ctx.gotError() ? 5 : 0;
}
