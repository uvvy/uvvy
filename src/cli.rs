#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    Live,
    #[cfg(feature = "fake")]
    Fake,
    #[cfg(feature = "fake")]
    Headless,
    #[cfg(feature = "fake")]
    Replay(u64),
    #[cfg(feature = "fake")]
    Bench(u64, u64),
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Mode, String> {
    match args.next().as_deref() {
        None => Ok(Mode::Live),
        #[cfg(feature = "fake")]
        Some("--fake-data") => fixture(args),
        #[cfg(not(feature = "fake"))]
        Some("--fake-data") => Err("Build with --features fake to use --fake-data".into()),
        Some("--live") => Err("Live mode is the default. Start Uvvy without --live.".into()),
        Some(_) => Err("Start Uvvy without arguments, or use --features fake -- --fake-data for offline fixtures".into()),
    }
}

#[cfg(feature = "fake")]
fn fixture(mut args: impl Iterator<Item = String>) -> Result<Mode, String> {
    let mut headless = false;
    let mut replay = false;
    let mut bench = false;
    let mut seed = None;
    let mut messages = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" if !headless => headless = true,
            "--replay" if !replay && args.next().as_deref() == Some("mixed-inbox") => replay = true,
            "--bench-cache" if !bench => bench = true,
            "--seed" if seed.is_none() => {
                seed = Some(
                    args.next()
                        .and_then(|v| v.parse().ok())
                        .ok_or("expected numeric seed")?,
                )
            }
            "--messages" if messages.is_none() => {
                messages = Some(
                    args.next()
                        .and_then(|v| v.parse().ok())
                        .ok_or("expected message count")?,
                )
            }
            _ => {
                return Err(
                    "Invalid fixture option. Use --headless, --replay mixed-inbox or --bench-cache"
                        .into(),
                );
            }
        }
    }
    match (headless, replay, bench) {
        (false, false, true) => Ok(Mode::Bench(messages.unwrap_or(10000), seed.unwrap_or(48))),
        (_, true, false) if messages.is_none() => Ok(Mode::Replay(seed.unwrap_or(48))),
        (_, false, false) if seed.is_none() && messages.is_none() => {
            Ok(if headless { Mode::Headless } else { Mode::Fake })
        }
        _ => Err("incompatible options".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mode(command: &str) -> Result<Mode, String> {
        parse(command.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn only_empty_command_line_starts_accounts() {
        assert_eq!(mode(""), Ok(Mode::Live));
        for arg in [
            "--live",
            "--headless",
            "--replay mixed-inbox",
            "--bench-cache",
            "--fake-dtaa",
        ] {
            assert!(mode(arg).is_err());
        }
    }

    #[cfg(not(feature = "fake"))]
    #[test]
    fn missing_feature_refuses_fixtures_without_starting_accounts() {
        assert!(mode("--fake-data").unwrap_err().contains("--features fake"));
    }

    #[cfg(feature = "fake")]
    #[test]
    fn fake_data_is_explicit_for_desktop_and_tools() {
        assert_eq!(mode("--fake-data"), Ok(Mode::Fake));
        assert_eq!(mode("--fake-data --headless"), Ok(Mode::Headless));
        assert_eq!(
            mode("--fake-data --headless --replay mixed-inbox --seed 23"),
            Ok(Mode::Replay(23))
        );
        assert_eq!(
            mode("--fake-data --bench-cache --messages 200"),
            Ok(Mode::Bench(200, 48))
        );
        assert!(mode("--fake-data --live").is_err());
    }
}
