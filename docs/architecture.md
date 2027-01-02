# Architecture

vinux is a Cargo workspace with four crates:

| Crate | What it is |
| --- | --- |
| `vinux-core` | Recipes, host probes, the doctor, fix, sessions, WayVR and the live stream. No UI, no C. |
| `vinux-xr` | Reads the live stream from a running OpenXR runtime. The only crate with `unsafe` code. |
| `vinux-gui` | The desktop app (iced): an overview, the doctor's report with fixes, the live view and the session. |
| `vinux` | The `vinux` binary: opens the app, or runs `doctor`, `fix`, `revert`, `run`, `stop`, `wayvr` and `live` in the terminal. |

Recipes live in [`devices/`](../devices), one TOML file per headset, and are compiled into `vinux-core` by
its build script. Adding a headset does not touch Rust.

## From recipe to report

```
devices/*.toml ──► Catalog ──┐
                             ├──► doctor::run ──► Report ──► render::text / render::json / the app
/sys, /dev, env ──► Host ────┘
```

1. `Catalog::load` reads the built-in recipes, then the user's own from `~/.config/vinux/devices/`. A user
   recipe with the same `id` replaces the built-in one. A broken recipe is skipped and reported, never fatal.
2. `usb::scan` lists the USB devices in sysfs. A headset is *plugged in* when a device marked
   `identifies = true` in its recipe is present.
3. For each plugged-in headset the doctor produces findings: one per USB device the recipe lists, then one
   per `[[require]]` entry.
4. `system::findings` adds facts about the machine that hold for any headset: session, GPU, the selected
   OpenXR and OpenVR runtimes.
5. `Report::verdict` boils it down: no headset, ready, works with warnings, or not ready.

## Requirements and probes

A `[[require]]` entry says what must be true and how bad it is when it is not. Its `kind` selects a probe:

| `kind` | Checks | Extra fields | Fix can make it true |
| --- | --- | --- | --- |
| `device-access` | The user can open the devices the runtime talks to (usbfs and hidraw nodes). | | yes, udev rules |
| `usb-power-on` | Every USB device of the headset is exempt from autosuspend. | | yes, udev rules |
| `kernel-param` | `/sys/module/<module>/parameters/<param>` holds a value. | `module`, `param`, `expect` | yes, when the parameter is writable and systemd is there |
| `command` | A command is installed (on `PATH` or in an Envision prefix). | `name` | no |
| `file-capability` | An installed command carries a file capability. | `command`, `capability` | yes, for `cap_sys_nice` |
| `library` | A shared library is installed and the libraries it names as needed are there too. | `soname` | no |

`Probe` in `recipe.rs` is the enum behind `kind`, and `Probe::observe` in `check.rs` dispatches each variant
to one function that returns an `Observation`: whether the requirement holds, and the evidence. The
requirement's `severity` decides the status when it does not hold.

A library on disk is not always one that loads. A system update that replaces a library it was built against
(`libopencv_core.so.500` becoming `.501`) leaves it in place and useless, and a runtime that cannot load its
tracker quietly does without. So `library` also reads what the file names as needed (`elf.rs`: the
`DT_NEEDED` entries of its dynamic section, a few small reads whatever the file's size) and looks for each
where the dynamic linker would: the directories the library asks for itself (`DT_RUNPATH`, with `$ORIGIN`),
`LD_LIBRARY_PATH`, `/etc/ld.so.conf` and what it includes, and the usual library directories. It goes one
level deep, and a file that is not a 64-bit little-endian ELF object is not judged.

To add a probe kind: add the variant to `Probe`, a function and a match arm in `check.rs`, an arm in
`remedy` in `fix/plan.rs` (an action, or `None` when only the user can do it), tests for both outcomes, and
a row in this table and in [Adding a device](adding-a-device.md).

Probes only observe. Changing the machine is the job of fix.

## Fix

```
Report's unmet requirements ──► fix::plan ──► Plan ──► the user reviews it
                                                           │
                              Request { actions } ◄────────┘
                                     │  sudo / pkexec vinux privileged '<request>'
                                     ▼
                  Action ──► Effects ──► the machine, and /var/lib/vinux/journal.json
```

1. **Plan.** `fix::plan` runs the same checks as the doctor and maps each unmet requirement to at most one
   `Action` (`remedy` in `fix/plan.rs`). Requirements that share an action share a step. What vinux cannot
   change goes into the plan as a manual step with the recipe's instructions. A step is optional when every
   requirement it serves has severity `info`.
2. **Review.** The plan is shown first: `render::plan` in the terminal, the review screen in the app.
   `Action::preview` gives the exact file an action writes.
3. **Apply.** vinux runs as the user. To change the machine it starts itself again with administrator
   rights (`sudo` or `doas` in a terminal, `pkexec` otherwise) as `vinux privileged '<request>'` and reads the
   outcomes back as JSON.
4. **Journal.** Every applied action is recorded in `/var/lib/vinux/journal.json` together with the effects
   that undo it. `fix::revert` plays them back, latest first. An undo that fails stays in the journal.

There are three actions:

| Action | Effects |
| --- | --- |
| `UdevRules` | Write `/etc/udev/rules.d/70-vinux-<recipe>.rules`, then `udevadm control --reload`, `trigger` and `settle`. |
| `FileCapability` | Add the capability to the file's `security.capability` attribute, keeping the ones it has. |
| `ModuleParam` | Write `/etc/tmpfiles.d/vinux-<module>-<param>.conf` so systemd sets it at boot, and write the live value in `/sys`. |

An `Effect` is one primitive change (write or remove a file, write a value, set or remove an extended
attribute, run a command). Carrying one out returns its inverse, which is how the journal gets written
without any action knowing how to undo itself.

### What the privileged side trusts

The process with administrator rights is the only one that writes, and it trusts nothing it is handed:

- A request names actions (`{"action":"udev-rules","recipe":"hp-vr1000","devices":[...]}`), never file
  contents, paths to write or commands to run. The privileged side renders the files itself.
- `Action::validate` runs again there. It refuses recipe ids, module names and values that could escape
  their file, relative paths, and any capability outside `GRANTABLE` (`cap_sys_nice` only). A recipe cannot
  turn vinux into a way to hand out `cap_sys_admin`.
- Nothing is changed unless the journal can be written first.
- The journal is the one thing it acts on from disk, since undoing means replaying it. vinux writes it with
  mode 644 into a directory only the administrator can write to, and refuses to apply or undo anything
  while the file or its directory could have been written by someone else.
- `vinux privileged` refuses to run on the real machine without administrator rights, and `vinux fix` and
  `vinux revert` refuse to run as root: whether *you* can open the headset has to be checked as you.

When an action is already in place and its requirement still fails (the udev rules are installed but the
headset was not replugged), the plan does not offer it again. It tells the user what else to try.

## Run

```
recipe modes ──┐
               ├──► run::plan ──► Plan ──► vinux run ──► runtime (child process)
doctor, /proc ─┘                             │   ▲
                                             │   └── run::begin / run::end: the OpenXR runtime selection
                                             ▼
                                      Events (JSON Lines) ──► the terminal, or the app's session page
```

A recipe can name **modes**: `[[mode]]` entries with an `id`, a `name`, a `description`, an `env` table and
the `needs` of the mode: ids of requirements it cannot work without, even ones that are only a warning for
the headset as a whole. A mode may not set variables that decide what code gets loaded (`PATH`, `LD_PRELOAD`
and the like).

1. **Plan.** `run::plan` picks the mode, finds the runtime's binary and its OpenXR manifest (they share an
   install prefix, in `/usr` and in a prefix Envision built) and refuses with a reason when something stands
   in the way: no headset, an unknown mode, a runtime vinux cannot start, failures in the doctor's report, a
   mode whose `needs` the doctor did not find met (with what it saw), a runtime that is already running.
2. **Begin.** `run::begin` writes a record to `$XDG_STATE_HOME/vinux/session.json` with what
   `~/.config/openxr/1/active_runtime.json` was (absent, a link, or a file), and only then points it at the
   runtime's manifest.
3. **Supervise.** `vinux run` starts the runtime in its own process group with the mode's environment,
   passes on what it writes, and says it is ready when the runtime's socket appears. It ends the session
   when it is told to (Ctrl+C, `vinux stop`), when nobody reads its output any more, or when the runtime
   quits.
4. **End.** `run::end` puts the selection back, unless something else changed it in the meantime, and
   removes the record. A record whose owner is no longer alive is an abandoned session; the next
   `vinux run` or `vinux stop` ends it.

Unlike fix, none of this needs administrator rights: it touches one file in the user's own configuration,
and the record of what it was is written first.

The app does not start the runtime itself. **Start VR** runs `vinux run --json` and reads its events, the
same way the live view runs `vinux live --json` (`feed.rs`). Closing the window asks that command to stop,
so the session ends cleanly with it. A session started in a terminal shows up in the app through the
record, and can be stopped from there.

A mode can be picked on the session page at any time; it is what the next session starts in. While a session
runs in another mode, the page offers **Restart VR in** that mode (`Session::pending`): the session is asked
to stop, whoever started it, and a new one is started once a look at the machine shows the old one gone. If
something stands in the way by then, the restart is dropped instead of going off by itself later.

## Windows in VR

`vinux_core::wayvr` is small next to `run`, because a VR session has already done the hard part: a runtime
is up and selected. WayVR just needs that, an installed release and a layout the user locked in:

- `locate` finds the newest release in `~/Applications`, going by the version in its name (`v26.8.0`, read
  numerically, so `v9` does not look newer than `v26`).
- `check` reads the same gate-table shape as `run::plan`: not installed, no locked layout
  (`~/.config/wayvr/headlock.json5`), no VR session running, most telling reason first.
- `prepare` copies that locked layout into the file WayVR reads when it starts
  (`conf.d/zz-saved-state.json5`), so every session opens the same way.
- It is tracked exactly like a VR session (a record under `$XDG_STATE_HOME`, `Host::process_alive` shared
  with `run::state`), so `vinux wayvr --close` and an abandoned WayVR both work the same way.

`vinux wayvr` opens it on top of whatever VR session is running and `vinux-gui`'s session page runs that
command through the same feed as the VR session and the live view.

## Controllers

A recipe's `[[controller]]` entries name the motion controllers that pair with the PC's own Bluetooth, by
hand and by the name they announce. `vinux_core::controllers` asks BlueZ about them through its own client,
`bluetoothctl`, the way the desktop's Bluetooth settings do: `look` reads `devices` and `info` into a `Link`
(not paired, paired, connected) and the charge when the controller reports one, and `change` connects or
disconnects one with a timeout, since a controller that is switched off never answers. Both run as the user:
nothing here needs administrator rights or goes through `fix`. Only a well-formed address ever reaches the
command line, and a request the controller cannot take (connecting one that is already connected, or one
that is not paired) is refused before `bluetoothctl` is asked. `Host::output` runs the program it finds, so
tests put a stand-in `bluetoothctl` (`fixture::bluetooth`) in the tree.

Pairing a controller for the first time needs its own pairing button, so it stays in the desktop's
settings. Picking a controller up again after it dropped out mid-session is the runtime's job (its driver
has to reopen the device), not vinux's.

## Recentring

`vinux_xr::recenter` is the one place outside `raw.rs` that talks to something other than OpenXR: Monado
ships `libmonado`, a small management library with its own C ABI (`mnd_root_create`, `mnd_root_recenter_local_spaces`,
`mnd_root_destroy`), loaded with `libloading` rather than linked, since not every runtime has it and nothing
should fail to build without one installed. `vinux_core::live::libmonado` finds it the same way the OpenXR
loader finds `library_path`: next to the manifest, unless the path is bare, in which case the dynamic linker
is left to find it. The result-code mapping lives in two small pure functions (`created_ok`, `interpret`) so
it is unit-tested without ever touching a real library; the FFI call itself is not.

## Live

```
                    ┌──► Printer ──► the terminal
runtime ──► Observer ──► Records ──┼──► a file (a recording) ──► replay ──► Records again
           (vinux-xr)   (JSON Lines) └──► the app: Feed ──► Session ──► scene ──► Camera ──► canvas
```

Everything live is one stream of `Record`s (`vinux_core::live`), written as JSON Lines:

| Record | Says |
| --- | --- |
| `hello` | What is being watched: the runtime, the space positions are in, whether positions are tracked at all. Opens the stream, and opens it again after every reconnect. |
| `frame` | Where every device was at one moment: position, rotation, whether each is tracked, velocity. |
| `status` | Why there are no frames: no runtime yet (the stream keeps trying), or one that cannot be watched (the stream ends). |

`vinux live --json` writes that stream. Saved to a file it is a recording, and `VINUX_REPLAY` plays one back
at the pace it was made. The terminal output, the app's live view and a recording are the same stream read
by different consumers, so each of them can be tested from a recording, without a runtime.

**Reading the runtime.** `vinux_xr::Observer` connects to the runtime as a second OpenXR application with a
headless session (`XR_MND_headless`): it gets no display and no focus, so the application in the headset
is not disturbed. It lists the runtime's devices and locates each one through `XR_MNDX_xdev_space`. That
extension is Monado's own and is not in the Khronos registry, so its few bindings are written by hand in
`vinux-xr/src/raw.rs`, which is the only file allowed `unsafe` code. The OpenXR loader is loaded at run
time: vinux builds and runs on a machine without it.

**Choosing the runtime.** The loader takes the runtime from the environment, and a process may only change
its environment safely before it has threads. So `live::missing_environment` says what is missing (the
manifest of an installed Monado or WiVRn when no runtime is selected, and the variables that keep the
client library quiet) and `vinux live` starts itself again with it. A runtime the user chose with
`XR_RUNTIME_JSON` is never overruled.

**Noticing things.** `live::Monitor` turns frames into events: a device appeared or disappeared, lost or
regained tracking, or moved more than 30 cm between two samples a tenth of a second apart. The terminal
prints them as they happen; the app logs them.

**The app.** The live view runs `vinux live --json` as a child process and reads its output
(`feed.rs`). The runtime's client library is somebody else's C code and the window should outlive it,
and the child already knows how to choose a runtime and reconnect. Leaving the view drops the feed, which
stops the child. From there on everything is plain data:

- `Session` holds the picture (the latest frame), three seconds of trail per device and the log.
- `scene` turns a session into shapes in room coordinates: the floor, trails, each device with its axes.
- `Camera` projects those onto the canvas. It circles a point, like the scene view of a game editor.
- `Viewport` strokes the result and turns drags and scrolls into camera moves.

## The host

No probe or effect touches `/sys`, `/dev`, `/etc` or the environment directly. Everything goes through
`Host`, which resolves paths under a root directory and holds a copy of the environment. On a real machine
the root is `/`.

Pointing the root elsewhere gives a *captured tree*: a directory that holds the files vinux would read and
write. That is how the test suite runs the real doctor and the real fix against machines that do not exist,
and how `VINUX_SYSROOT` lets you try vinux without a headset. A few things differ in a captured tree:

- Device nodes are ordinary files; their permissions stand in for access to the device.
- `security.*` extended attributes cannot be set without root, so each is stored next to its file as
  `<file>.xattr.<name>`.
- Commands such as `udevadm` are not run, and no password is asked for: the tree belongs to the user.

`vinux_core::fixture` (behind the `fixture` feature) builds such trees.

## Testing

- `vinux-core`: unit tests per module against fixture trees.
- `wayvr`: like `run`, against fixture trees; the real AppImage is never started in a test.
- `vinux-xr`: what a located space means, as pure functions. Connecting needs a runtime and is not tested
  automatically.
- `vinux`: the real binary run against fixture trees, checking output, exit codes and the files it leaves.
  `vinux live` is fed recordings. No test talks to a real runtime: the two that exercise waiting point
  the loader at a manifest that does not exist.
- `vinux-gui`: the view rendered headless with `iced_test` and searched for the text it must show, and the
  app driven message by message with its tasks run to the end, so applying and undoing change a fixture
  tree for real.
  The live view is fed `fixture::live_session`, a recorded session that never happened, and its geometry
  (camera, scene, pointer) is tested as pure functions.
  `cargo test -p vinux-gui -- --ignored snapshots` writes PNGs of the main states to
  `$TMPDIR/vinux-snapshots` for a visual check.

GUI tests draw with the software renderer (`ICED_TEST_BACKEND=tiny-skia`, set in `.cargo/config.toml`), so
they need no GPU. With the GPU renderer every test thread opens its own Vulkan device, which is slower and
can crash inside the Vulkan loader.
