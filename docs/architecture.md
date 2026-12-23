# Architecture

vinux is a Cargo workspace with three crates:

| Crate | What it is |
| --- | --- |
| `vinux-core` | Recipes, host probes and the doctor. No UI, no side effects. |
| `vinux-gui` | The desktop app (iced). Draws a report, rescans on a timer. |
| `vinux` | The `vinux` binary: opens the app, or runs `vinux doctor` in the terminal. |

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

| `kind` | Checks | Extra fields |
| --- | --- | --- |
| `device-access` | The user can open the devices the runtime talks to (usbfs and hidraw nodes). | |
| `usb-power-on` | Every USB device of the headset is exempt from autosuspend. | |
| `kernel-param` | `/sys/module/<module>/parameters/<param>` holds a value. | `module`, `param`, `expect` |
| `command` | A command is installed (on `PATH` or in an Envision prefix). | `name` |
| `file-capability` | An installed command carries a file capability. | `command`, `capability` |
| `library` | A shared library is installed. | `soname` |

`Probe` in `recipe.rs` is the enum behind `kind`, and `Probe::observe` in `check.rs` dispatches each variant
to one function that returns an `Observation`: whether the requirement holds, and the evidence. The
requirement's `severity` decides the status when it does not hold.

To add a probe kind: add the variant to `Probe`, a function and a match arm in `check.rs`, tests for both
outcomes, and a row in this table and in [Adding a device](adding-a-device.md).

Probes only observe. The planned `fix` step will add the matching "apply" and "revert" for each kind, driven
by the same recipe entries.

## The host

No probe touches `/sys`, `/dev` or the environment directly. Everything goes through `Host`, which resolves
paths under a root directory and holds a copy of the environment. On a real machine the root is `/`.

Pointing the root elsewhere gives a *captured tree*: a directory that holds the files a probe would read.
That is how the test suite runs the real doctor against machines that do not exist, and how
`VINUX_SYSROOT` lets you try vinux without a headset. Two things differ in a captured tree:

- Device nodes are ordinary files; their permissions stand in for access to the device.
- `security.*` extended attributes cannot be set without root, so each is stored next to its file as
  `<file>.xattr.<name>`.

`vinux_core::fixture` (behind the `fixture` feature) builds such trees.

## Testing

- `vinux-core`: unit tests per module against fixture trees.
- `vinux`: the real binary run against fixture trees, checking output and exit codes.
- `vinux-gui`: the view rendered headless with `iced_test` and searched for the text it must show.
  `cargo test -p vinux-gui -- --ignored snapshots` writes PNGs of the main states to
  `$TMPDIR/vinux-snapshots` for a visual check.
