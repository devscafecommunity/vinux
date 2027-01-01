# vinux

Get old and new VR headsets running on Linux, including the ones nobody supports any more.

Getting a headset to work on Linux usually means collecting udev rules, kernel parameters, runtime patches
and environment variables from forum posts until it runs. vinux turns that into data: one recipe per headset
that says how to recognise it and what the machine needs, and tools that read those recipes.

vinux does not replace [Monado](https://monado.dev), [Envision](https://gitlab.com/gabmus/envision) or
WiVRn. It sits on top of them and knows what each headset needs from them.

![The vinux app: the overview, with the headset, whether VR runs and the way to the other pages](docs/img/home.png)

*The app running against the built-in demo machine (see [Try it without a headset](#try-it-without-a-headset)).*

## Status

Early. Today vinux has five tools, in a terminal and in one app:

- The **doctor** detects the headset that is plugged in, checks everything its recipe asks for and tells you
  what is wrong. It is read-only.
- **Fix** makes the changes the doctor asks for that vinux can make itself: udev rules, a file capability
  for the runtime, a kernel parameter. It shows every change before making it, and `vinux revert` puts
  everything back.
- **Live** shows where the runtime says the headset and the controllers are while a session runs, in a 3D
  view of the room, and logs what goes wrong: tracking lost, a device that jumps. It is read-only too.
- **Run** starts a VR session: the runtime, in the mode you pick for the headset, selected as the OpenXR
  runtime for as long as it runs. Stopping puts everything back.
- **WayVR** carries the desktop's windows into the headset, once there is a VR session to put them in.
  vinux does not install it (that means trusting a binary off the network, which is for you to decide); it
  notices it, carries over the layout you locked in, opens it and closes it.

Games and calibration come next. See the [roadmap](docs/roadmap.md).

| Headset | Runtime | Recipe |
| --- | --- | --- |
| HP Windows Mixed Reality Headset (VR1000) | Monado, `wmr` driver | [`devices/hp-vr1000.toml`](devices/hp-vr1000.toml) |

Your headset is not there? A recipe is one TOML file: [Adding a device](docs/adding-a-device.md).

## Build

Needs a recent stable Rust toolchain (edition 2024).

```sh
cargo build --release
./target/release/vinux
```

## Use

```sh
vinux                    # open the app: overview, doctor, live view and session
vinux run                # start a VR session and stay with it; Ctrl+C stops it
vinux run --mode room-scale   # in another of the headset's modes
vinux stop               # stop the session, from anywhere
vinux recenter           # move the view to where the headset is now
vinux wayvr              # open WayVR on top of the session that is running
vinux wayvr --close      # close it, from anywhere
vinux doctor             # the same report in the terminal
vinux doctor --json      # for scripts
vinux fix                # show what vinux would change, then ask before changing it
vinux fix --dry-run      # only show it
vinux fix --optional     # include the changes that are only suggestions
vinux revert             # undo everything vinux changed
vinux live               # watch the runtime: every device once a second, events as they happen
vinux live --window      # the same in the app: the room in 3D
vinux live --json        # the stream itself, 30 samples a second; saved to a file it is a recording
```

`vinux doctor` and `vinux fix` exit with:

| Code | Meaning |
| --- | --- |
| 0 | The headset should work. There may be warnings. |
| 1 | Something the headset requires is missing, or a change could not be made. |
| 2 | vinux was used in a way it refuses, such as `vinux fix` as root. |
| 3 | No headset vinux knows is plugged in. |

### Starting VR

![The session page: VR running, the headset's modes and what the runtime writes](docs/img/session.png)

`vinux run`, or **Start VR** in the app, starts the headset's runtime and stays with it:

- It starts the runtime in one of the headset's **modes**. A mode is a name for the environment the runtime
  needs: the VR1000 has *Rotation only* (`WMR_SLAM=0`, the default, because it is what works) and *Room
  scale*. Modes come from the recipe. In the app a mode can be picked at any time: while VR runs in another
  one, **Restart VR in** the mode you picked takes it there.
- It selects that runtime in `~/.config/openxr/1/active_runtime.json`, so OpenXR applications find it, after
  writing down what was there.
- It says when the runtime accepts applications and passes on everything it logs. A runtime that gives up
  is reported with its own last words, which is usually the whole diagnosis.
- Stopping (Ctrl+C, `vinux stop`, **Stop VR**, or closing the app) asks the runtime to quit and puts the
  runtime selection back as it was. A session that died without cleaning up is cleaned up by the next
  `vinux run` or `vinux stop`.

vinux will not start a session while the doctor has failures, while another runtime is running (one that
Envision started, say), or for a runtime other than Monado. A mode can have needs of its own: *Room scale*
on the HP VR1000 needs Basalt, and is refused with the reason while Basalt is missing or cannot be loaded.

`vinux run` exits with 0 when the session was stopped, 1 when it could not start or ended by itself, and 3
when no known headset is plugged in.

### Windows in VR

`vinux wayvr`, or **Open WayVR** on the session page, puts the desktop's windows into the headset with
[WayVR](https://github.com/olekolek1000/wayvr-dashboard). It does three things a README full of manual steps
used to:

- carries the layout you locked in WayVR once (`headlock.json5`) into the file it reads when it starts, so
  every session opens the same way;
- refuses with the reason when it cannot open: WayVR is not installed, there is no locked layout yet, or
  there is no VR session running to put windows into;
- tracks it like a session, so `--close` (or the button) closes it from anywhere, and one that died without
  cleaning up is found by the next command.

vinux never fetches WayVR itself. Put a release AppImage in `~/Applications`, open it once, lay your windows
out, lock the layout, and close it; from then on `vinux wayvr` carries that layout over every time.

### Controllers

`vinux controllers`, or the app's **Controllers** page, shows the headset's motion
controllers (the ones its recipe lists) and whether each is paired with this PC, connected, and how much
charge it has left when it says. `vinux controllers connect left` and `vinux controllers disconnect right`,
or the page's buttons, connect or disconnect one through the PC's Bluetooth, the same way the desktop's
Bluetooth settings do. Pair a controller there once; from then on vinux can connect it.

### Recentring

Taking the headset off and putting it back on, or lying down, can leave the view turned away from where it
should be: `vinux recenter`, or **Recentre** on the session page, moves the runtime's view back to wherever
the headset is facing right now. It needs Monado's own `libmonado`, next to whatever runtime is running;
runtimes without it, or without a VR session already up, say why they could not.

### What fix changes

![The doctor's report](docs/img/doctor.png)

![The review screen listing each change and the file it writes](docs/img/review.png)

*The review screen. Nothing is changed before you press Apply and give your password.*

| Problem | Change | Where |
| --- | --- | --- |
| You cannot open the headset's devices, or the kernel suspends them | udev rules for the headset's USB ids | `/etc/udev/rules.d/70-vinux-<headset>.rules` |
| The runtime may not raise its own priority | `cap_sys_nice` on the runtime's binary | the binary's `security.capability` attribute |
| A kernel module parameter has the wrong value | Set it now, and again at every boot | `/etc/tmpfiles.d/vinux-<module>-<parameter>.conf` |

Run vinux as yourself. It asks for your administrator password (through `sudo` in a terminal, polkit in the
app) only when it applies or undoes changes. What it changed is recorded in `/var/lib/vinux/journal.json`,
which is what `vinux revert` and the app's **Undo changes** read.

What vinux cannot do for you, such as installing Monado or moving the headset to a USB 3 port, stays on the
report with instructions.

### Watching the runtime

![The live view: a 3D room with the headset and both controllers, their trails, and a log of events](docs/img/live.png)

*The live view playing the built-in demo session (see [Try it without a headset](#try-it-without-a-headset)).*

When the picture in the headset is wrong, the first question is whether the runtime knows where things
are. `vinux live`, or **Live view** in the app, answers it while the session runs:

- every device the runtime drives, with its position, its rotation and whether each is tracked;
- the room in 3D, with a trail behind each device. Drag to turn it, scroll to move closer, or jump to the
  **Top** and **Side** views;
- a log of what went wrong, with the time: a device appeared or disappeared, lost or regained tracking, or
  jumped more than 30 cm between two samples;
- whether the runtime tracks positions at all. With rotation-only tracking every position is a fixed guess,
  and the view says so.

It connects next to whatever is running in the headset and takes neither the display nor the input from it.
It waits for a runtime to start and reconnects when one comes back. This needs a runtime with the
`XR_MND_headless` extension, which Monado and WiVRn have. SteamVR does not, so it cannot be watched.

To keep what you saw, or to send it to someone who can help:

```sh
vinux live --json > session.jsonl          # record until you press Ctrl+C
VINUX_REPLAY=session.jsonl vinux live      # play it back, in the terminal
VINUX_REPLAY=session.jsonl vinux live --window   # or in the app
```

`vinux live` exits with 1 when the runtime cannot be watched and with 2 when a recording cannot be played.

### Try it without a headset

vinux can work on a captured machine instead of the real one. This writes a demo machine with an HP VR1000
plugged in and Monado installed but nothing set up, and points vinux at it:

```sh
cargo run -p vinux-core --features fixture --example fixture -- /tmp/vr unconfigured
alias demo='env VINUX_SYSROOT=/tmp/vr HOME=/home/vr PATH=/usr/bin ./target/release/vinux'
demo doctor
demo fix       # changes files under /tmp/vr only, so it asks for no password
demo revert
demo           # the app, on the same machine
```

A demo machine has no udev, so the rules get written but the devices stay closed and the report says so.
Other machines: `fresh` (nothing installed) and `ready` (fully set up).

The live view has a demo too: six seconds of someone walking a circle, in which a controller loses its
position and another one jumps.

```sh
cargo run -p vinux-core --features fixture --example live_session > /tmp/session.jsonl
VINUX_REPLAY=/tmp/session.jsonl ./target/release/vinux live --window
```

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace
```

How the pieces fit: [Architecture](docs/architecture.md).

## License

[MIT](LICENSE).
