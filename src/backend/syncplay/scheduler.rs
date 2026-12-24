use std::collections::VecDeque;

use super::super::remote_control::SyncPlayCommand;

const RECENT_COMMAND_LIMIT: usize = 64;

#[derive(Default)]
pub struct SyncPlayCommandScheduler {
    last_emitted_at_ms: Option<i64>,
    recent_commands: VecDeque<SyncPlayCommand>,
}

impl SyncPlayCommandScheduler {
    pub fn accept(&mut self, command: &SyncPlayCommand) -> bool {
        let emitted_at_ms = command
            .emitted_at
            .as_deref()
            .or(command.when.as_deref())
            .and_then(|timestamp| chrono::DateTime::parse_from_rfc3339(timestamp).ok())
            .map(|timestamp| timestamp.timestamp_millis());

        if emitted_at_ms
            .zip(self.last_emitted_at_ms)
            .is_some_and(|(incoming, latest)| incoming < latest)
            || self.recent_commands.contains(command)
        {
            return false;
        }

        if let Some(emitted_at_ms) = emitted_at_ms {
            self.last_emitted_at_ms = Some(
                self.last_emitted_at_ms
                    .map_or(emitted_at_ms, |latest| latest.max(emitted_at_ms)),
            );
        }
        self.recent_commands.push_back(command.clone());
        if self.recent_commands.len() > RECENT_COMMAND_LIMIT {
            self.recent_commands.pop_front();
        }
        true
    }

    pub fn reset(&mut self) {
        self.last_emitted_at_ms = None;
        self.recent_commands.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(emitted_at: &str, name: &str) -> SyncPlayCommand {
        SyncPlayCommand {
            command: name.into(),
            position_ticks: None,
            when: None,
            emitted_at: Some(emitted_at.into()),
            playlist_item_id: Some("queue-item".into()),
        }
    }

    #[test]
    fn rejects_duplicate_and_out_of_order_commands() {
        let mut scheduler = SyncPlayCommandScheduler::default();
        let latest = command("2026-01-01T00:00:02Z", "Pause");
        assert!(scheduler.accept(&latest));
        assert!(!scheduler.accept(&latest));
        assert!(!scheduler.accept(&command("2026-01-01T00:00:01Z", "Unpause")));
    }

    #[test]
    fn accepts_distinct_commands_without_emitted_timestamps() {
        let mut scheduler = SyncPlayCommandScheduler::default();
        assert!(scheduler.accept(&command_without_emitted_at("Pause")));
        assert!(!scheduler.accept(&command_without_emitted_at("Pause")));
        assert!(scheduler.accept(&command_without_emitted_at("Unpause")));
    }

    #[test]
    fn uses_server_execution_time_to_reject_late_arriving_older_commands() {
        let mut scheduler = SyncPlayCommandScheduler::default();
        let mut later = command_without_emitted_at("Pause");
        later.when = Some("2026-01-01T00:00:02Z".into());
        assert!(scheduler.accept(&later));

        let mut earlier = command_without_emitted_at("Unpause");
        earlier.when = Some("2026-01-01T00:00:01Z".into());
        assert!(!scheduler.accept(&earlier));
    }

    fn command_without_emitted_at(name: &str) -> SyncPlayCommand {
        SyncPlayCommand {
            command: name.into(),
            position_ticks: None,
            when: None,
            emitted_at: None,
            playlist_item_id: None,
        }
    }
}
