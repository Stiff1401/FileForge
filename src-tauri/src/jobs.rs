//! Ensures only one long-running disk job (scan, duplicate search, …) runs at
//! a time. Two jobs reading the same drives would slow each other down, and a
//! scan replaces index rows the duplicate search is working on.

use std::sync::{Arc, Mutex};

use crate::error::{AppError, AppResult};

#[derive(Default)]
pub struct JobLock {
    current: Mutex<Option<&'static str>>,
}

/// Releases the lock when dropped. Owns an `Arc` so it can move into the
/// worker thread.
pub struct JobGuard {
    lock: Arc<JobLock>,
}

impl JobLock {
    /// `name` is shown to the user if another job is refused ("Scan", …).
    pub fn try_begin(self: &Arc<Self>, name: &'static str) -> AppResult<JobGuard> {
        let mut cur = self
            .current
            .lock()
            .map_err(|_| AppError::Internal("Job-Sperre ist beschädigt".into()))?;
        if let Some(running) = *cur {
            return Err(AppError::Validation(format!(
                "Gerade läuft bereits: {running}. Bitte warten oder abbrechen."
            )));
        }
        *cur = Some(name);
        drop(cur);
        Ok(JobGuard { lock: Arc::clone(self) })
    }

    #[cfg(test)]
    pub fn current(&self) -> Option<&'static str> {
        self.current.lock().ok().and_then(|c| *c)
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if let Ok(mut cur) = self.lock.current.lock() {
            *cur = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive() {
        let lock = Arc::new(JobLock::default());
        {
            let _g = lock.try_begin("Scan").unwrap();
            assert_eq!(lock.current(), Some("Scan"));
            assert!(lock.try_begin("Duplikatsuche").is_err());
        }
        assert_eq!(lock.current(), None);
        assert!(lock.try_begin("Duplikatsuche").is_ok());
    }
}
