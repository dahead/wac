//! The sound server's output **sinks** — the device list pavucontrol shows.
//!
//! Linux only, and the reason it exists is that cpal has no PipeWire or
//! PulseAudio host: on Linux it can only offer its ALSA one, which enumerates
//! alsa-lib's PCM configuration rather than the machine's outputs. Measured
//! here 2026-09-11, with a single USB DAC connected and nothing else playing,
//! that was 52 entries — `null`, five rate-converter plugins, `oss`, `speex`,
//! `upmix`, `vdownmix`, and every card's `hw:`/`plughw:`/`front:`/`surround*:`/
//! `iec958:` spelling, including three HDMI outputs whose cards have no active
//! profile at all. The server reported one sink, which is what the user has.
//!
//! PipeWire answers the PulseAudio protocol (via `pipewire-pulse`), so talking
//! Pulse here covers both servers with one binding. A machine running neither
//! gets `None` and [`crate::output`] falls back to the ALSA card list.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use libpulse_binding::callbacks::ListResult;
use libpulse_binding::context::{Context, FlagSet, State};
use libpulse_binding::mainloop::standard::{IterateResult, Mainloop};
use libpulse_binding::proplist::{Proplist, properties};

/// How long to wait for the server to answer before giving up on it. Generous
/// against a busy server, short enough that a machine with no server at all
/// does not visibly stall the settings panel: the socket is either there or it
/// is not, and a refused connection returns long before this.
const TIMEOUT: Duration = Duration::from_millis(400);

/// One output the server offers.
#[derive(Debug, Clone)]
pub(crate) struct Sink {
    /// The server's own name for it, e.g.
    /// `alsa_output.usb-Micronas_UAC3556B-00.analog-stereo`. Stable across
    /// reboots and replugs, which is what makes it safe to store in the config.
    pub name: String,
    /// The human name, as pavucontrol shows it — "Composite USB-Device Analog
    /// Stereo".
    pub description: String,
}

/// Every sink the sound server offers, or `None` if no server answered.
///
/// `None` and `Some(vec![])` are different answers and the caller must treat
/// them so: no server means fall back to ALSA, whereas a server with no sinks
/// means the machine genuinely has no output configured and inventing ALSA
/// entries would only offer devices that cannot be reached.
pub(crate) fn sinks() -> Option<Vec<Sink>> {
    let deadline = Instant::now() + TIMEOUT;

    let mut proplist = Proplist::new()?;
    // Best-effort: the name is what shows up in pavucontrol's stream list.
    let _ = proplist.set_str(properties::APPLICATION_NAME, "wac");
    let mut mainloop = Mainloop::new()?;
    let mut context = Context::new_with_proplist(&mainloop, "wac", &proplist)?;
    if context.connect(None, FlagSet::NOFLAGS, None).is_err() {
        tracing::debug!("no PulseAudio/PipeWire server to connect to");
        return None;
    }

    // Wait for the connection to settle. `iterate(false)` does not block, so
    // the deadline is real rather than advisory.
    loop {
        if pump(&mut mainloop, deadline).is_none() {
            context.disconnect();
            return None;
        }
        match context.get_state() {
            State::Ready => break,
            State::Failed | State::Terminated => {
                tracing::debug!("sound server refused the connection");
                context.disconnect();
                return None;
            }
            _ => {}
        }
    }

    let found: Rc<RefCell<Vec<Sink>>> = Rc::new(RefCell::new(Vec::new()));
    let done = Rc::new(Cell::new(false));
    let op = {
        let (found, done) = (found.clone(), done.clone());
        context
            .introspect()
            .get_sink_info_list(move |result| match result {
                ListResult::Item(info) => {
                    // A sink with no name cannot be addressed, so it cannot be
                    // offered; there is nothing to put in the config.
                    if let Some(name) = info.name.as_deref() {
                        let description = info
                            .description
                            .as_deref()
                            .filter(|d| !d.is_empty())
                            .unwrap_or(name)
                            .to_string();
                        found.borrow_mut().push(Sink {
                            name: name.to_string(),
                            description,
                        });
                    }
                }
                ListResult::End | ListResult::Error => done.set(true),
            })
    };

    while !done.get() {
        if pump(&mut mainloop, deadline).is_none() {
            context.disconnect();
            return None;
        }
    }
    drop(op);
    context.disconnect();

    let sinks = Rc::try_unwrap(found).ok()?.into_inner();
    tracing::debug!(count = sinks.len(), "sound server sinks");
    Some(sinks)
}

/// One non-blocking turn of the mainloop. `None` once the deadline has passed
/// or the loop has given up, so every wait above has an end.
fn pump(mainloop: &mut Mainloop, deadline: Instant) -> Option<()> {
    match mainloop.iterate(false) {
        IterateResult::Success(_) => {}
        IterateResult::Quit(_) | IterateResult::Err(_) => {
            tracing::debug!("sound server mainloop stopped");
            return None;
        }
    }
    if Instant::now() >= deadline {
        tracing::debug!("sound server did not answer in time");
        return None;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    /// What this machine's sound server actually reports. Ignored by default:
    /// it needs a running server, and the answer is the machine's, not a fact
    /// about the code.
    ///
    /// ```text
    /// cargo test -p audio -- --ignored --nocapture sinks_report
    /// ```
    #[test]
    #[ignore]
    fn sinks_report() {
        match super::sinks() {
            None => println!("no sound server answered; the ALSA fallback would be used"),
            Some(sinks) => {
                println!("=== sinks, as the picker would list them ===");
                for s in &sinks {
                    println!("  sink:{:<55} {}", s.name, s.description);
                }
                println!("{} sink(s)", sinks.len());
            }
        }
    }
}
