//! The `corelane run` command.
//!
//! The engine does the work, and `corelane_core::text` puts what it did in
//! words. What is here sends those lines to the terminal.

#[cfg(windows)]
pub(crate) use windows::{recover, serve};

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use corelane_core::config::Config;
    use corelane_core::datadir::DataDirError;
    use corelane_core::output::Lines;
    use corelane_core::run::{self, Inbox, Recovered, Report, RunError, Served};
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

    /// What went wrong while serving and when it ended, each as a line
    /// for standard error. Nothing, when serving went on until it was
    /// asked to stop and everything was put back.
    fn complaints(served: &Served) -> Vec<String> {
        let mut complaints: Vec<String> = served
            .errors
            .iter()
            .map(|error| match error {
                RunError::DataDir(DataDirError::NeedsAdministrator) => {
                    "run needs administrator rights; start it from an elevated terminal".to_owned()
                }
                error => error.to_string(),
            })
            .collect();
        match served.left {
            0 => {}
            1 => complaints.push(
                "1 setting could not be put back and stays on record; run `corelane reset` to \
                 try it again"
                    .to_owned(),
            ),
            left => complaints.push(format!(
                "{left} settings could not be put back and stay on record; run `corelane \
                 reset` to try them again"
            )),
        }
        complaints
    }

    /// Places programs as `config` says until Ctrl+C, saying what happens
    /// on standard output and what went wrong on standard error. Returns
    /// whether all went well: serving went on until it was asked to stop,
    /// and everything was put back.
    pub(crate) fn serve(config: Config, topology: &Topology) -> bool {
        let complaints = serve_until_stopped(config, topology).unwrap_or_else(|why| vec![why]);
        if complaints.is_empty() {
            return true;
        }
        // By now everything is put back as far as it could be, and a
        // reader that is stuck must not keep the program from ending: this
        // is not waited for either.
        if let Ok(mut errors) = Lines::to(std::io::stderr()) {
            for complaint in complaints {
                errors.say(format!("error: {complaint}"));
            }
            let _ = errors.finish(LAST_WORDS);
        }
        false
    }

    /// Serves until it is asked to stop or cannot go on, and returns what
    /// went wrong on the way, if anything did.
    ///
    /// # Errors
    ///
    /// Says why serving could not even be tried.
    fn serve_until_stopped(config: Config, topology: &Topology) -> Result<Vec<String>, String> {
        let inbox = Inbox::new();
        run::stop_on_break(inbox.remote()).map_err(|error| {
            format!("could not listen for Ctrl+C and for the end of the session: {error}")
        })?;
        let mut lines = Lines::to(std::io::stdout())
            .map_err(|error| format!("could not start writing output: {error}"))?;
        let served = run::serve(config, &inbox, |report| {
            if let Some(line) = line(&report, topology) {
                lines.say(line);
            }
        });
        // Said when it stopped because it was asked to. What it could not
        // put back then is not left at that: see `complaints`.
        if served.errors.is_empty() {
            lines.say("corelane has stopped.".to_owned());
        }
        // Everything is put back by now, as far as it could be. A reader
        // that is stuck does not keep the program from ending.
        let _ = lines.finish(LAST_WORDS);
        Ok(complaints(&served))
    }

    /// Puts back what a corelane that did not get to stop left changed,
    /// for when there is nothing to serve with: a configuration or a
    /// processor that cannot be used is no reason to leave programs as
    /// that corelane left them. What came of it goes to standard output,
    /// and what went wrong to standard error.
    ///
    /// Without administrator rights there is nothing to be done, and
    /// nothing more is said: `run` needs them anyway, and the person is
    /// told why it did not start already.
    pub(crate) fn recover() {
        // Only for the words. Without it the programs are put back all the
        // same, and no more is said than that the record was gone through.
        let topology = corelane_core::topology::detect().ok();
        let mut said = Vec::new();
        let mut unsaid = false;
        let recovered = run::recover(|report| match &topology {
            Some(topology) => said.extend(text::report(&report, topology)),
            None => unsaid = true,
        });
        if unsaid {
            said.push(
                "the record an earlier corelane left of its changes was gone through; the \
                 processor could not be read, so what came of each is not said here"
                    .to_owned(),
            );
        }
        if let Ok(mut lines) = Lines::to(std::io::stdout()) {
            for line in said {
                lines.say(line);
            }
            let _ = lines.finish(LAST_WORDS);
        }
        let complaint = match recovered {
            // Another corelane has the record, and looks after it.
            Ok(Recovered::Done { left: 0 } | Recovered::InUse)
            | Err(RunError::DataDir(DataDirError::NeedsAdministrator)) => return,
            Ok(Recovered::Done { left }) => complaints(&Served {
                errors: Vec::new(),
                left,
            })
            .concat(),
            Err(error) => format!(
                "what an earlier corelane may have left changed could not be seen to: {error}"
            ),
        };
        if let Ok(mut errors) = Lines::to(std::io::stderr()) {
            errors.say(format!("error: {complaint}"));
            let _ = errors.finish(LAST_WORDS);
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
        fn serving_that_ended_well_leaves_nothing_to_complain_of() {
            let served = Served {
                errors: Vec::new(),
                left: 0,
            };
            assert_eq!(complaints(&served), Vec::<String>::new());
        }

        #[test]
        fn what_stays_on_record_is_counted_and_reset_is_named() {
            let left = |left| {
                complaints(&Served {
                    errors: Vec::new(),
                    left,
                })
            };
            assert_eq!(
                left(1),
                [
                    "1 setting could not be put back and stays on record; run `corelane reset` to \
                  try it again"
                ]
            );
            assert_eq!(
                left(3),
                [
                    "3 settings could not be put back and stay on record; run `corelane reset` \
                  to try them again"
                ]
            );
        }

        #[test]
        fn everything_that_went_wrong_is_said() {
            let served = Served {
                errors: vec![
                    RunError::WatchEnded,
                    RunError::DataDir(DataDirError::NeedsAdministrator),
                ],
                left: 2,
            };
            let complaints = complaints(&served);
            assert_eq!(complaints.len(), 3, "{complaints:?}");
            assert_eq!(complaints[0], RunError::WatchEnded.to_string());
            // Said in terms of the command, not of the directory.
            assert_eq!(
                complaints[1],
                "run needs administrator rights; start it from an elevated terminal"
            );
            assert!(complaints[2].starts_with("2 settings could not be put back"));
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
