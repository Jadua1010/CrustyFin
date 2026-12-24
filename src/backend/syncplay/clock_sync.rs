use std::time::Duration;

pub struct ClockSync;

impl ClockSync {
    pub fn measure(
        request_sent_ms: i64,
        response_received_ms: i64,
        request_reception: &str,
        response_transmission: &str,
    ) -> Option<(i64, i64)> {
        let request_received_ms = chrono::DateTime::parse_from_rfc3339(request_reception)
            .ok()?
            .timestamp_millis();
        let response_sent_ms = chrono::DateTime::parse_from_rfc3339(response_transmission)
            .ok()?
            .timestamp_millis();
        let server_elapsed_ms = response_sent_ms.saturating_sub(request_received_ms).max(0);
        let round_trip_ms = response_received_ms
            .saturating_sub(request_sent_ms)
            .saturating_sub(server_elapsed_ms)
            .max(0);
        let offset_ms = ((request_received_ms.saturating_sub(request_sent_ms) as i128
            + response_sent_ms.saturating_sub(response_received_ms) as i128)
            / 2)
        .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        Some((round_trip_ms, offset_ms))
    }

    pub fn delay_until(when_ms: Option<i64>, local_now_ms: i64, server_offset_ms: i64) -> Duration {
        let delay_ms = when_ms
            .map(|when| {
                when.saturating_sub(local_now_ms.saturating_add(server_offset_ms))
                    .max(0) as u64
            })
            .unwrap_or(0);
        Duration::from_millis(delay_ms)
    }

    pub fn command_position_secs(
        command: &str,
        position_ticks: Option<i64>,
        when_ms: Option<i64>,
        server_now_ms: i64,
    ) -> Option<f64> {
        position_ticks.map(|ticks| {
            let mut position = ticks.max(0) as f64 / 10_000_000.0;
            if matches!(command, "Play" | "Unpause")
                && let Some(when) = when_ms
            {
                position += server_now_ms.saturating_sub(when).max(0) as f64 / 1000.0;
            }
            position
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_clock_measurement_accounts_for_server_processing_time() {
        assert_eq!(
            ClockSync::measure(
                1_000,
                1_100,
                "1970-01-01T00:00:01.020Z",
                "1970-01-01T00:00:01.040Z",
            ),
            Some((80, -20))
        );
    }

    #[test]
    fn scheduled_play_advances_position_if_its_deadline_has_passed() {
        assert_eq!(
            ClockSync::command_position_secs("Unpause", Some(200_000_000), Some(10_200), 10_500),
            Some(20.3)
        );
        assert_eq!(
            ClockSync::command_position_secs("Pause", Some(200_000_000), Some(10_200), 10_500),
            Some(20.0)
        );
    }

    #[test]
    fn scheduled_deadline_is_not_truncated_to_an_arbitrary_window() {
        assert_eq!(
            ClockSync::delay_until(Some(50_000), 10_000, 0),
            Duration::from_secs(40)
        );
    }
}
