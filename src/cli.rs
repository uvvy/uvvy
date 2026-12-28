pub enum Mode {
    Desktop,
    #[cfg(feature = "live")]
    Live,
    Headless,
    Replay(u64),
    Bench(u64, u64),
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Mode, String> {
    let mut args = args.by_ref().peekable();
    if args.peek().is_some_and(|s| s == "--live") {
        args.next();
        if args.next().is_some() {
            return Err("Use --live alone".into());
        }
        #[cfg(feature = "live")]
        return Ok(Mode::Live);
        #[cfg(not(feature = "live"))]
        return Err("Build with --features live to enable accounts".into());
    }
    let mut headless = false;
    let mut replay = false;
    let mut bench = false;
    let mut seed = None;
    let mut messages = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" => headless = true,
            "--replay" if args.next().as_deref() == Some("mixed-inbox") => replay = true,
            "--bench-cache" => bench = true,
            "--seed" => {
                seed = Some(
                    args.next()
                        .and_then(|v| v.parse().ok())
                        .ok_or("expected numeric seed")?,
                )
            }
            "--messages" => {
                messages = Some(
                    args.next()
                        .and_then(|v| v.parse().ok())
                        .ok_or("expected message count")?,
                )
            }
            _ => {
                return Err(format!(
                    "invalid option {arg}. Use --headless, --replay mixed-inbox or --bench-cache"
                ));
            }
        }
    }
    match (headless, replay, bench) {
        (false, false, true) => Ok(Mode::Bench(messages.unwrap_or(10000), seed.unwrap_or(48))),
        (_, true, false) if messages.is_none() => Ok(Mode::Replay(seed.unwrap_or(48))),
        (_, false, false) if seed.is_none() && messages.is_none() => Ok(if headless {
            Mode::Headless
        } else {
            Mode::Desktop
        }),
        _ => Err("incompatible options".into()),
    }
}
