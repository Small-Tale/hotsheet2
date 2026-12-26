//! Faithful fakes for the first-party notifiers' own boundaries (HS2-PT5ZYX). The
//! provider-neutral fakes (HTTP, commands) stay in `hotsheet_notify::testing`.

use std::sync::Mutex;

use hotsheet_notify::DeliveryError;
use hotsheet_sync::LockExt;

use crate::email::{EmailSender, SmtpConfig};

/// Records formatted messages instead of opening SMTP connections.
#[derive(Default)]
pub struct RecordingSmtp {
    sent: Mutex<Vec<(SmtpConfig, String)>>,
    failure: Option<DeliveryError>,
}

impl RecordingSmtp {
    pub fn failing(error: DeliveryError) -> RecordingSmtp {
        RecordingSmtp {
            sent: Mutex::new(Vec::new()),
            failure: Some(error),
        }
    }

    pub fn sent(&self) -> Vec<(SmtpConfig, String)> {
        self.sent.lock_or_recover().clone()
    }
}

impl EmailSender for RecordingSmtp {
    fn send(&self, config: &SmtpConfig, email: &lettre::Message) -> Result<(), DeliveryError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        self.sent.lock_or_recover().push((
            config.clone(),
            String::from_utf8_lossy(&email.formatted()).into_owned(),
        ));
        Ok(())
    }
}
