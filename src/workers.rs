use anyhow::{Context, Result};
use std::{env, ffi::OsStr, num::NonZeroUsize, thread};

const VARIABLE: &str = "RAPLACE_TEMPLATING_CORES";

fn default_count() -> NonZeroUsize {
    thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
}

fn count(explicit: Option<NonZeroUsize>, setting: Option<&OsStr>) -> Result<NonZeroUsize> {
    if let Some(explicit) = explicit {
        return Ok(explicit);
    }
    if let Some(setting) = setting {
        return setting
            .to_str()
            .with_context(|| format!("{VARIABLE} must be a positive integer"))?
            .parse()
            .with_context(|| format!("{VARIABLE} must be a positive integer"));
    }
    Ok(default_count())
}

pub fn initialize(explicit: Option<NonZeroUsize>) -> Result<()> {
    let setting = env::var_os(VARIABLE);
    rayon::ThreadPoolBuilder::new()
        .num_threads(count(explicit, setting.as_deref())?.get())
        .build_global()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_available_logical_cpus() {
        assert_eq!(
            count(None, None).unwrap(),
            thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
        );
    }

    #[test]
    fn explicit_jobs_override_the_environment() {
        let setting = Some(OsStr::new("1"));
        assert_eq!(count(None, setting).unwrap().get(), 1);
        assert_eq!(count(NonZeroUsize::new(15), setting).unwrap().get(), 15);
        assert_eq!(
            count(NonZeroUsize::new(16), Some(OsStr::new("bad")))
                .unwrap()
                .get(),
            16
        );
    }

    #[test]
    fn rejects_invalid_worker_counts() {
        for invalid in ["", "0", "-1", "many", "1.5"] {
            assert!(
                count(None, Some(OsStr::new(invalid)))
                    .unwrap_err()
                    .to_string()
                    .contains(VARIABLE)
            );
        }
    }
}
