# Roadmap

Each step is one pull request. Steps without a mark do not exist yet.

| | Step | What it adds |
| --- | --- | --- |
| done | **Doctor** | Recipes, USB detection, read-only checks, the app and `vinux doctor`. First recipe: HP VR1000. |
| done | **Fix** | `vinux fix`, `vinux revert` and the same in the app: udev rules, a file capability for the runtime and kernel module parameters, reviewed before they are applied, recorded in a journal and undone on request. |
| done | **Live** | `vinux live` and the app's live view: where the runtime says every device is, 30 times a second, in a 3D view of the room, with a log of tracking losses and jumps. Sessions can be recorded and played back. |
| done | **Run** | `vinux run`, `vinux stop` and **Start VR** in the app: the runtime started in one of the headset's modes and selected as the OpenXR runtime while it runs. The app became a dashboard: overview, doctor, live view, session. |
| done | **Windows in VR** | `vinux wayvr` and the session page's WayVR card carry over the layout locked into WayVR once and open and close it on top of a VR session. Installing it is left to the user: that is trusting a binary off the network. |
| done | **Recentring** | `vinux recenter` and the session page's Recentre button move the runtime's view to the headset's current position, through Monado's `libmonado`. |
| next | **Games** | List the VR games in the Steam library and start them with the OpenVR bridge (xrizer) set up. |
| | **Deeper diagnosis** | Is the headset's display connected and seen as a headset? Is the USB link dropping (`error -71` in the kernel log)? Are the controllers paired? |
| | **More headsets** | The rest of the WMR family first, since Monado's driver already lists their USB ids. Then Rift, Vive and Index, PSVR, and standalone headsets over WiVRn. |
| | **Runtime patches** | Recipes can carry patches for the runtime, such as the WMR controller fixes that made the VR1000 usable, and vinux builds a runtime with them. Upstream what can be upstreamed. |
| | **Tune** | Calibration in the app: controller offsets, floor height, tracking mode. |
| | **Packaging** | AUR package, AppImage, CI. |
| | **Languages** | Translations, Portuguese first. |

## What fix leaves for later

- **Installing software.** Missing commands and libraries (Monado, Basalt) stay manual steps. That needs one
  backend per distro, and belongs with *Runtime patches*, which has to build a runtime anyway.
- **Machines without systemd.** A kernel module parameter is made permanent with `tmpfiles.d`. Without
  `systemd-tmpfiles` the requirement stays a manual step.
- **Kernel command line.** vinux does not edit bootloader configuration. It sets a module parameter through
  `tmpfiles.d`, which is the same on every bootloader but happens a moment into boot. For
  `usbcore.autosuspend` that means USB devices connected before then keep the old default until they are
  replugged; the headset's own devices are covered by the udev rules either way. A parameter that must be
  on the command line cannot be a `kernel-param` fix today.

## What windows in VR leaves for later

- **Installing WayVR.** vinux notices a release in `~/Applications`; it does not fetch one. Fetching and
  verifying a binary release is its own piece of work, and trusting one is a decision for the user, not a
  default `vinux fix` would make.
- **Locking the layout from vinux.** The layout is locked in WayVR itself, with the headset on; vinux only
  carries over what is already there.
- **Other window managers.** WayVR is the one in the ritual this toolkit started from.

## What run leaves for later

- **Other runtimes.** Sessions start Monado. WiVRn and SteamVR are not started by vinux yet.
- **A runtime that is installed but broken.** The doctor's `command` check passes when the binary exists.
  One that cannot load its libraries (after a distro update moved a library it was built against) fails when
  the session starts, with the loader's message in the log. *Deeper diagnosis* should catch it earlier.
- **Remembering the mode.** The app starts in the headset's default mode every time it is opened.
- **The OpenVR bridge and the overlay.** They belong to *Games* and *Windows in VR*.

## What live leaves for later

- **Other runtimes.** Live connects as a headless OpenXR session and reads device poses through Monado's
  `XR_MNDX_xdev_space`. Monado and WiVRn have both. SteamVR has neither.
- **Judging what it sees.** Live reports events it can be sure of: tracking lost, a jump. It does not yet
  say "the headset is lying still and its yaw is drifting", which is the kind of conclusion *Deeper
  diagnosis* is for. The stream already carries what that needs.
- **Buttons, sticks and battery.** The stream has poses only.
- **What each device is.** The runtime's device list has names but no roles, so the view draws a headset and
  a controller the same way.
- **Recording from the app.** `vinux live --json > file` records; the app can only play.

## Where the VR1000 "ritual" goes

vinux started from the manual steps it took to get an HP VR1000 working. Each maps to a step above:

| Manual step | Step |
| --- | --- |
| udev rules that keep the headset's USB devices awake | Doctor checks it. Fix writes it. |
| `usbcore.autosuspend=-1` in the bootloader | Doctor checks it. Fix sets it, through `tmpfiles.d` instead of the bootloader. |
| `setcap cap_sys_nice` on `monado-service` after every update | Doctor checks it. Fix applies it, again after each update. |
| `monado-cli test`, and judging the tracking by putting the headset on | Live shows what the runtime tracks, from outside the headset. |
| Script that counts USB drops in the kernel log | Deeper diagnosis |
| Monado rebuilt with the WMR controller patch | Runtime patches |
| `WMR_SLAM=0` and the Envision start order | Run: the *Rotation only* mode, and one command that starts and stops. |
| Overlay launcher (`wmr-wayvr.sh`) | Windows in VR |
| Web tuner for controller offsets | Tune |
