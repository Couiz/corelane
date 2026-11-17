//! The `corelane run` command.
//!
//! The engine does the work, and `corelane_core::text` puts what it did in
//! words. What is here sends those lines to the terminal.

#[cfg(windows)]
pub(crate) use windows::serve;

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use corelane_core::config::Config;
    use corelane_core::datadir::DataDirError;
    use corelane_core::output::Lines;
    use corelane_core::run::{self, Inbox, Report, RunError};
    use corelane_core::text;
    use corelane_core::topology::Topology;

    /// How long the last lines are waited for when everything is over.
    const LAST_WORDS: Duration = Duration::from_secs(2);

    /// A report as a line for the terminal; `None` for what is not worth
    /// one.
    fn line(report: &Report, topology: &Topology) -> Option<String> {
        let line = text::report(report, topology)?;
        Some(match report {
            // Only someone at a terminal can stop it this way.
            Report::Ready { .. } => format!("{line} Press Ctrl+C to stop."),
            _ => line,
        })
    }

    /// Places programs as `config` says until Ctrl+C, saying what happens
    /// on standard output and what went wrong on standard error. Returns
    /// whether all went well.
    pub(crate) fn serve(config: Config, topology: &Topology) -> bool {
        match serve_until_stopped(config, topology) {
            Ok(()) => true,
            Err(message) => {
                // By now everything is put back, and a reader that is
                // stuck must not keep the program from ending: this is not
                // waited for either.
                if let Ok(mut errors) = Lines::to(std::io::stderr()) {
                    errors.say(format!("error: {message}"));
                    let _ = errors.finish(LAST_WORDS);
                }
                false
            }
        }
    }

    fn serve_until_stopped(config: Config, topology: &Topology) -> Result<(), String> {
        let inbox = Inbox::new();
        run::stop_on_break(inbox.remote())
            .map_err(|error| format!("could not listen for Ctrl+C: {error}"))?;
        let mut lines = Lines::to(std::io::stdout())
            .map_err(|error| format!("could not start writing output: {error}"))?;
        let served = run::serve(config, &inbox, |report| {
            if let Some(line) = line(&report, topology) {
                lines.say(line);
            }
        });
        if served.is_ok() {
            lines.say("corelane has stopped.".to_owned());
        }
        // Everything is put back by now. A reader that is stuck does not
        // keep the program from ending.
        let _ = lines.finish(LAST_WORDS);
        match served {
            Ok(()) => Ok(()),
            Err(RunError::DataDir(DataDirError::NeedsAdministrator)) => {
                Err("run needs administrator rights; start it from an elevated terminal".to_owned())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    #[cfg(test)]
    mod tests {
        use corelane_core::engine::Notice;

        use super::*;

        fn this_machine() -> Topology {
            corelane_core::topology::detect().unwrap()
        }

        #[test]
        fn the_terminal_is_told_how_to_stop() {
            let topology = this_machine();
            assert_eq!(
                line(&Report::Ready { processes: 312 }, &topology).unwrap(),
                "corelane is running and has looked at 312 processes. Press Ctrl+C to stop."
            );
        }

        #[test]
        fn other_reports_are_passed_on_as_they_are() {
            let topology = this_machine();
            assert_eq!(
                line(&Report::Paused, &topology).unwrap(),
                "paused: everything is put back"
            );
            assert_eq!(
                line(&Report::Notice(Notice::BackgroundOff), &topology).unwrap(),
                "[background] no longer applies"
            );
        }
    }
}
