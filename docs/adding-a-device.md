# Adding a device

A headset is one TOML file in [`devices/`](../devices). Start from
[`hp-vr1000.toml`](../devices/hp-vr1000.toml).

## Try a recipe without rebuilding

Put the file in `~/.config/vinux/devices/` and run `vinux doctor`. Recipes there are loaded on every run,
and one with the same `id` as a built-in recipe replaces it. If the file has a mistake, the doctor lists it
under "Skipped recipes" with the reason.

## The format

```toml
schema = 1                    # recipe format version
id = "hp-vr1000"              # also the file name: hp-vr1000.toml
name = "HP Windows Mixed Reality Headset (VR1000)"
vendor = "HP"
family = "Windows Mixed Reality"
released = 2017               # optional
runtime = "Monado"            # the OpenXR runtime that drives it
driver = "wmr"                # the driver inside that runtime
```

### `[[usb]]`: the devices the headset exposes

Run `lsusb` with the headset plugged in and unplugged to find them.

```toml
[[usb]]
id = "03f0:0367"              # vid:pid as lsusb prints it
name = "Headset control"
role = "hmd"                  # hmd | sensors | controller | audio | hub
identifies = true             # seeing this device means the headset is plugged in
required = true               # the headset cannot work without it
min_speed_mbps = 5000         # optional: slowest link it works on (5000 = USB 3)
```

- At least one entry needs `identifies = true`. Leave it off for parts shared between models, such as hubs
  or the sensor board every WMR headset uses.
- `role` matters for access checks: the runtime opens `hmd`, `sensors` and `controller` devices itself.

### `[[require]]`: what must be true on the machine

```toml
[[require]]
id = "monado"                 # unique within the recipe
kind = "command"              # which probe to run
name = "monado-service"       # fields of that probe
severity = "fail"             # fail | warn | info: what it means when this is not met
title = "Monado is installed"
why = "Monado is the OpenXR runtime that carries the WMR driver for this headset."
fix = "Install Monado from your distro, or let Envision build it with its WMR profile."
```

| `severity` | Use it when |
| --- | --- |
| `fail` | The headset will not work. |
| `warn` | It works, but badly or unreliably. |
| `info` | It is a suggestion. |

Probe kinds and their fields are listed in [Architecture](architecture.md#requirements-and-probes).

Write `title` as the state you want ("Monado is installed"), `why` as what goes wrong without it, and `fix`
as what the user should do. Text between backticks is shown as code.

### `[[known_issue]]`: what goes wrong even when every check passes

```toml
[[known_issue]]
title = "Controllers are rotation-only"
detail = "Monado's WMR driver tracks these controllers with their IMU alone."
workaround = "..."            # optional
seen_on = "Monado 25.1.0"     # optional, the setup you saw it on
```

## Before opening a pull request

- State in a comment at the top of the recipe where the facts come from: driver source, udev rules, your
  own machine. Only list what you have checked.
- Run `cargo test --workspace`. The tests load every recipe in `devices/`.
- Paste the output of `vinux doctor` with the headset plugged in into the pull request.
