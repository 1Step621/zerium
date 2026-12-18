//! Automatically recorded application state, persisted separately from user settings.

use serde::{Deserialize, Serialize};

use crate::app::storage::JsonStore;

pub(crate) type StateStore = JsonStore<AppState>;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct AppState {
    pub(crate) support_reminder: SupportReminderState,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct SupportReminderState {
    launches_since_reminder: u64,
    last_shown_at: Option<u64>,
}

const FIRST_REMINDER_LAUNCHES: u64 = 5;
const REPEAT_REMINDER_LAUNCHES: u64 = 10;
const REMINDER_INTERVAL_SECS: u64 = 14 * 24 * 60 * 60;

impl SupportReminderState {
    /// Record every launch; defer an eligible reminder while another modal is open.
    pub(crate) fn record_launch(&mut self, now: u64, can_show: bool) -> bool {
        self.launches_since_reminder = self.launches_since_reminder.saturating_add(1);
        let due = match self.last_shown_at {
            None => self.launches_since_reminder >= FIRST_REMINDER_LAUNCHES,
            Some(last_shown) => {
                self.launches_since_reminder >= REPEAT_REMINDER_LAUNCHES
                    && now.saturating_sub(last_shown) >= REMINDER_INTERVAL_SECS
            }
        };
        if !can_show || !due {
            return false;
        }
        self.launches_since_reminder = 0;
        self.last_shown_at = Some(now);
        true
    }
}
