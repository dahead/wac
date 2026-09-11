# Which outputs the picker offers

The settings panel's OUTPUT row steps through the machine's audio outputs. What
"the machine's outputs" means is not the same question on all three platforms,
and getting it wrong on one of them is what this document is about.

## The failure

Until 2026-09-11 the list came straight from cpal's device enumeration on every
platform. On Linux that produced **52 entries for a machine with one connected
DAC**. The first was `alsa:null` — a stub that opens successfully and discards
every sample — and the second was a rate-converter plugin that cannot open at
all. So pressing `+` twice from the system default silenced the player, and
because a failed open used to leave no engine behind (see below), the row then
froze and could not be stepped back.

## Why Linux is different

cpal has an ALSA host and a JACK host. It has **no PipeWire or PulseAudio host**.
So on Linux it enumerates alsa-lib's PCM *configuration*: `null`, `oss`, `speex`,
`upmix`, `vdownmix`, five rate converters, and every card's `hw:` / `plughw:` /
`front:` / `surround21:` … / `iec958:` spelling — including cards with no active
profile, whose PCMs exist in the config file and nowhere else.

The sound server knows the real answer. On the machine this was measured on,
`pactl list short sinks` reported one sink, and so did pavucontrol:

```
alsa_output.usb-Micronas_UAC3556B-00.analog-stereo   Composite USB-Device Analog Stereo
```

Windows and macOS never had the problem. cpal's WASAPI host enumerates
`EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)` — the active endpoints, named by
`DEVPKEY_Device_FriendlyName`, which is the list in the system sound panel. Its
CoreAudio host enumerates `kAudioHardwarePropertyDevices`. Both are already the
machine's real outputs and are passed through untouched.

| | Source of the list | Change |
|---|---|---|
| Windows | WASAPI active endpoints | none |
| macOS | CoreAudio devices | none |
| Linux | sound-server sinks (`audio/src/sinks.rs`) | this |

## How a sink is selected

PulseAudio, not PipeWire natively: PipeWire answers the PulseAudio protocol
through `pipewire-pulse`, so one binding (`libpulse-binding`) covers both
servers, and a machine still running plain PulseAudio keeps working.

Playback then goes through cpal's ALSA `pulse` PCM with `PULSE_SINK` set to the
chosen sink before the open. This is the only route available: cpal resolves
devices out of its own enumeration, so a PCM name carrying the sink inline
(`pulse:DEVICE=…`) cannot be handed to it. Everything downstream — format
choice, dither, the late-callback counter, the stall watchdog — is untouched by
any of this.

**Verified, not assumed.** A 440 Hz tone was aimed through this same path at a
temporary null sink loaded for the purpose, and the routing read back out of the
server:

```
node 115  alsa_playback.probe  | PipeWire ALSA [probe] | target.object: wac_probe_sink
```

The stream landed on the sink asked for, not on the default. Re-verify it that
way — from inside the process, a stream on the wrong sink is indistinguishable
from one on the right sink. `every_offered_sink_opens` and
`plays_on_a_selected_sink` in `audio/src/output.rs` cover the rest of the path.

## EXCLUSIVE

Off by default. On, it adds the raw `hw:` / `plughw:` card PCMs underneath the
sinks: direct, bit-perfect output that bypasses the server entirely. Not the
default because taking a card exclusively stops every other application's audio,
and while the server holds the card those entries cannot be opened at all — on
this machine, with PipeWire playing through the USB DAC, all eleven of its PCMs
reported unopenable.

`sysdefault:` / `front:` / `surround*:` are *not* offered there. They reach a
card, but through alsa-lib's conversion layer, which is the thing someone asking
for bit-perfect output is trying to avoid.

## When no server is running

`sinks()` returns `None` — distinct from `Some(vec![])`, which means a server
that genuinely has no outputs — and the list falls back to the ALSA PCMs that
address a real card. The plugin stubs stay filtered out either way; they were
never a useful thing to offer.

## The selection is the user's

A device that refuses to open does **not** cause a fallback to some other
device. The panel's selection is authoritative: it is kept, the OUTPUT row marks
it `(BUSY)`, and a backoff retries that same device so it starts playing the
moment it frees up. The engine no longer holds the selection, because the engine
is the one thing here that can fail to exist — and when the selection lived
inside it, one bad pick erased the choice and froze the picker for the rest of
the session.
