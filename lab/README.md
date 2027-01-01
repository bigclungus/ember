# Ember Lab

Sign in from **Lab** or **Chat** in Ember desktop. The default relay is `https://apps.clung.us/ember-lab`. Complete sign-in in your browser and return to Ember. Both panels share a single session for up to 24 hours. Ember saves the hosted session in your operating system’s credential store so you can restart the IDE without resetting the expiry. If the store is unavailable, sign-in lasts only until the IDE closes or the session expires. Signing out of either panel ends it for both. A board reservation has its own shorter timeout. Each authorized user can see the holder, queue, countdown, serial output and optional HDMI preview. Only the current holder can program, reset or transmit.

One Linux host owns the Tang Nano 20K. Both connection modes below share the same board lock, lease checks and hardware implementation. Run only one mode per board.

## Set up the USB host

1. Connect the Tang and pass its USB debugger **and** UART through to the Linux host running the service. In WSL or Docker, check inside the environment that will actually run it. Attach just one matching board. There is no client-selected cable or board index.
2. Install Python 3.10+ and [openFPGALoader with Tang Nano 20K support](https://wiki.sipeed.com/hardware/en/tang/Tang-Nano-Doc/flash-in-linux.html). The service uses only Python's standard library. Give a dedicated, unprivileged service account access to the debugger and UART using local USB rules and serial permissions. Run the checks below as that account with the board idle.

```sh
openFPGALoader --list-boards | grep tangnano20k
openFPGALoader -b tangnano20k --detect
ls -l /dev/serial/by-id/ /dev/ttyUSB*
```

### Shared lab with outbound HTTPS

From a trusted USB host run the bridge with a temporary in-memory key.

```sh
python3 -EsB lab/bridge.py --pair --tty /dev/ttyUSB1
```

Verify the public fingerprint printed on startup with the relay operator, who must approve that fingerprint before the bridge can accept requests. Pairing creates a fresh key on each invocation. For a persistent service use `--key-file /path/to/host.key` instead of `--pair`. Generate 32 random bytes as 64 hex digits in a private regular file owned by the service account with mode 0600. Keep this file outside the shared desktop and workspaces. Never send it to users.

The bridge makes outbound HTTPS requests to the default relay and opens no listening port. The relay authenticates IDE users and sees the requests, bitstreams, serial traffic and preview frames. Only use `--relay` with a trusted HTTPS deployment. The bridge polls for commands while a programming operation runs, and sends each result once. On a lost response, check the board before issuing a new command. Restarting the bridge clears leases and the queue.

### Standalone lab with private profiles

For a private board on your own network, generate profiles for the people allowed to use it. Replace the example names. This creates a new private directory, never overwrites existing profiles and prints no tokens.

```sh
python3 lab/provision.py ~/.config/ember/lab-private Alice Bob
python3 lab/server.py --keys ~/.config/ember/lab-private/keys.json --tty /dev/ttyUSB1
```

Keep the service running. The server binds to `127.0.0.1:9173`. An existing private key file must be owned by the service account with mode 0600. It maps display names to distinct, random bearer tokens of 32 to 128 URL-safe characters. Set `EMBER_LAB_KEYS_FILE` instead of `--keys` or supply the same JSON via `EMBER_LAB_KEYS` from a secret manager. Restart when rotating tokens, after any active programming finishes. In-memory reservations end on restart.

### Hardware options for both modes

The default UART is `/dev/ttyUSB1` at 115200 baud, 8N1. Prefer a stable path under `/dev/serial/by-id` when available. Set `--baud` to match the design or `--tty -` to run without serial. The reader reconnects after USB interruptions. `--loader` accepts an operator-selected path to openFPGALoader. Restart after installing it. The Lab programmer indicator shows loader availability. A successful device operation is needed to confirm JTAG connectivity.

The service only accepts temporary SRAM loads by default. Start with **`--allow-flash`** if the group should also be able to overwrite persistent storage. The [reset command](https://trabucayre.github.io/openFPGALoader/guide/advanced.html) requests an FPGA reset, which can replace the current SRAM image. Treat all participants as trusted hardware developers. The service checks the GW2A-18C bitstream format and frame CRCs, but cannot verify pin voltages, circuit safety or bootloader behavior. Confirm constraints against the physical board before programming. Restrict direct USB access to the service account. Programs accessing the board directly bypass its reservations.

## Connect an IDE to a standalone lab

Privately give each person only their own `<name>.lab.json` file. Never share `keys.json`, put credentials in a workspace or display them in a shared terminal. Use a private channel such as SCP.

In your own account install that file as `~/.config/ember/lab.json` with mode 0600. On a different computer, open an SSH tunnel and leave it running while using the IDE.

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:9173:127.0.0.1:9173 lab-user@board-host
```

The SSH account only needs permission to forward to the local lab port. It does not need USB access. For a container running the service, terminate SSH in the same network namespace. Alternatively, use a trusted HTTPS proxy that forwards the authorization and lease headers, allows 8 MiB bodies, waits at least 150 seconds for responses and disables caching, automatic retries and secret logging. Keep the backend on loopback.

In **Lab**, click **Sign in**. When the local profile contains both `url` and `token`, Ember uses it directly. Move the private profile aside to restore shared lab sign-in.

## Program and observe

- **Take control** grants a 10-minute idle lease or puts you in the FIFO queue. Polling keeps your queue position for 30 seconds between polls. Watching the board doesn't renew ownership. Active device operations keep control until they finish, even across a client disconnect. **Release** hands off early. A stale lease cannot issue a new command after handoff.
- For a configured Tang Nano 20K project, choose **Build & Flash**. Ember compiles the selected software, stages [the ROM image](../docs/firmware.md) and asks for confirmation before synthesis, routing, packing and a volatile SRAM load. The running software CPU session keeps its existing program. A standalone RTL design can run without software.
- To inspect a build before programming, synthesize, route and pack the design in **Hardware**. In **Lab**, check the staged image and choose **Load SRAM** to try it. **Write flash** requires operator opt-in and a separate confirmation. Both accept single-image Apicula GW2A-18C `.fs` output up to 8 MiB, including compressed designs and initialized block RAM. The server runs a fixed loader command. It never executes uploaded HDL or build scripts.
- For a firmware image included as ROM data, rebuild and pack after changing it. **Send raw** sends exactly the chosen binary bytes (up to 1 MiB) on UART. Use it only when a compatible bootloader is waiting. There is no implicit bootloader handshake. Check its response in the console. At low baud rates keep transfers below the 120-second timeout.
- The UART console retains the latest 64 KiB in memory for all participants. Avoid sending secrets. A reported gap means output was overwritten or the server restarted. If a command times out or the connection drops, check the board state before manually retrying.

## Optional live HDMI

Sign in and select **RTL → Lab → HDMI** to watch without taking control. You can open the viewer before capture starts. It retries automatically when the signal returns.

The hosted lab uses a continuous, authenticated MJPEG stream at up to 30 fps. All viewers share the capture. The IDE keeps the latest frame when decoding falls behind, stops the stream when you hide the viewer, and reconnects on return. A separate [video sender](https://github.com/bigclungus/clungus/blob/main/infra/ember-lab/README.md#optional-hdmi-sender) forwards the local capture service on demand. It needs no board credential or reservation.

### Standalone JPEG fallback

If the server lacks a streaming endpoint, Ember can still read individual snapshots. On the host connect the Tang's HDMI output to a dedicated USB video capture device. Check that the chosen input really is the board before sharing it. In a private directory have a capture process atomically update a JPEG. For example, with a compatible V4L2 device and FFmpeg installed, run the following in a separate terminal as the service user.

```sh
umask 077
ffmpeg -nostdin -loglevel error -f v4l2 -i /dev/video0 -vf 'fps=3,scale=960:-2' \
  -c:v mjpeg -q:v 4 -f image2 -update 1 -atomic_writing 1 -y ~/.config/ember/lab-private/preview.jpg
```

Pass `--preview ~/.config/ember/lab-private/preview.jpg` to the bridge or standalone server. For a system service, use an absolute path readable inside its sandbox. A unit with `ProtectHome=yes` needs a location outside home directories. If the IDE keeps waiting for frames, verify that the running bridge uses the same file as the capture process and that its account can read it. The service accepts JPEG files up to 2 MiB with a modification time less than five seconds old. It never opens a camera on its own.

## Test without hardware

Run `python3 -B -m unittest discover -s lab` on Linux. The tests use a fake programmer, a mock relay and a real pseudo-terminal. They cover simultaneous reservation attempts, queue expiry, stale operations, handoff during a blocked flash, bitstream validation, preview expiry and serial traffic in both directions.

## Physical UART check

The [bundled probe](../ide/latch/README.md#try-the-tang-nano-20k) is also available as a two-client check. Coordinate exclusive use first. Verify the CST against the physical board, finish ongoing operations and stop the normal service. Run the first command on the build machine with the FPGA toolchain available. Transfer only this freshly built file to the USB host and run the second command there from a matching checkout.

```sh
EMBER_PROBE_OUTPUT="$PWD/probe.fs" cargo test --manifest-path ide/Cargo.toml --locked -p ember-latch verify_uart_probe -- --ignored
python3 -B lab/probe.py --program-sram probe.fs
```

The build refuses to overwrite an existing output. The probe runs a temporary loopback service on an unused port. It takes the board, queues a second client, programs SRAM, checks two serial replies from the second client, tests handoff and stops the service. The UART design stays in volatile memory until reset or reprogramming. Restart your normal service afterward.
