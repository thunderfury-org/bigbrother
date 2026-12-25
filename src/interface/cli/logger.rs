#[cfg(not(test))]
use std::{num::NonZeroU8, panic, thread};

#[cfg(not(test))]
use time::{
    UtcOffset,
    format_description::well_known::{
        self,
        iso8601::{Config, EncodedConfig, TimePrecision},
    },
};
#[cfg(not(test))]
use tracing::error;
#[cfg(not(test))]
use tracing_appender::rolling::Rotation;
#[cfg(test)]
use tracing_subscriber::EnvFilter;
#[cfg(not(test))]
use tracing_subscriber::{
    EnvFilter, Layer,
    filter::FilterFn,
    fmt::{self, time::OffsetTime},
    layer::SubscriberExt,
    util::SubscriberInitExt,
};
// Satisfy cargo::unused_dependencies under cfg(test), where file logging and panic hooks are gated off.
#[cfg(test)]
use {backtrace as _, tracing_appender as _};

#[cfg(not(test))]
const CONFIG: EncodedConfig = Config::DEFAULT
    .set_time_precision(TimePrecision::Second {
        decimal_digits: NonZeroU8::new(3),
    })
    .encode();

#[cfg(not(test))]
pub fn init(log_dir: &str) {
    let writer = tracing_appender::rolling::Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("bigbrother")
        .filename_suffix("log")
        .max_log_files(3)
        .build(log_dir)
        .expect("Failed to initialize rolling file appender");

    let access_log_writer = tracing_appender::rolling::Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("access.http")
        .filename_suffix("log")
        .max_log_files(3)
        .build(log_dir)
        .expect("Failed to initialize access log appender");

    let offset = match UtcOffset::current_local_offset() {
        Ok(o) => o,
        Err(_) => UtcOffset::UTC,
    };

    // Main application logger
    let app_logger = fmt::layer()
        .with_writer(writer)
        .with_timer(OffsetTime::new(offset, well_known::Iso8601::<CONFIG>))
        .with_ansi(false)
        .with_filter(FilterFn::new(|meta| {
            if *meta.level() > tracing::Level::INFO {
                return false;
            }

            // Exclude access log entries
            !(meta.is_event() && meta.target() == "bigbrother::interface::http::log")
        }));

    // Separate logger for access.log
    let access_logger = fmt::layer()
        .with_writer(access_log_writer)
        .with_timer(OffsetTime::new(offset, well_known::Iso8601::<CONFIG>))
        .with_ansi(false)
        .with_filter(EnvFilter::new("off,bigbrother::interface::http::log=info"));

    let _ = tracing_subscriber::registry()
        .with(access_logger)
        .with(app_logger)
        .try_init();

    log_panic();
}

#[cfg(test)]
pub fn init(log_dir: &str) {
    let _ = log_dir;
}

pub fn init_console() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("info"))
        .with_ansi(true)
        .try_init();

    #[cfg(not(test))]
    log_panic();
}

#[cfg(not(test))]
static PANIC_HOOK_ONCE: std::sync::Once = std::sync::Once::new();

#[cfg(not(test))]
fn log_panic() {
    PANIC_HOOK_ONCE.call_once(|| {
        // catch panic and log them using tracing instead of default output to StdErr
        panic::set_hook(Box::new(|info| {
            let thread = thread::current();
            let thread = thread.name().unwrap_or("unknown");

            let msg = match info.payload().downcast_ref::<&'static str>() {
                Some(s) => *s,
                None => match info.payload().downcast_ref::<String>() {
                    Some(s) => &**s,
                    None => "Box<Any>",
                },
            };

            let backtrace = backtrace::Backtrace::new();

            match info.location() {
                Some(location) => {
                    // without backtrace
                    if msg.starts_with("notrace - ") {
                        error!(
                            target: "panic", "thread '{}' panicked at '{}': {}:{}",
                            thread,
                            msg.replace("notrace - ", ""),
                            location.file(),
                            location.line()
                        );
                    }
                    // with backtrace
                    else {
                        error!(
                            target: "panic", "thread '{}' panicked at '{}': {}:{}\n{:?}",
                            thread,
                            msg,
                            location.file(),
                            location.line(),
                            backtrace
                        );
                    }
                }
                None => {
                    // without backtrace
                    if msg.starts_with("notrace - ") {
                        error!(
                            target: "panic", "thread '{}' panicked at '{}'",
                            thread,
                            msg.replace("notrace - ", ""),
                        );
                    }
                    // with backtrace
                    else {
                        error!(
                            target: "panic", "thread '{}' panicked at '{}'\n{:?}",
                            thread,
                            msg,
                            backtrace
                        );
                    }
                }
            }
        }));
    });
}
