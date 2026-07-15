use std::time::{Duration, Instant};

use crate::config::AgentConfig;
use crate::events::{Event, EventKind, EventLogger};
use crate::shutdown::{self, PlannedCommand, ShutdownOperation, ShutdownRequest};
use crate::ups::{LineState, UpsDriver, UpsSnapshot};
use crate::AppResult;

use super::state::now_secs;
use super::{SharedAgentState, SharedShutdownStatus, ShutdownStatusKind};

const LOW_THRESHOLD_CONFIRMATION_SAMPLES: u8 = 2;

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingShutdown {
    scheduled_at_secs: u64,
    due_at_secs: u64,
    due_at: Instant,
    total_delay_secs: u64,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ShutdownState {
    Idle,
    Pending(PendingShutdown),
    Started,
}

pub(super) fn update_shutdown_state<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
    snapshot: &UpsSnapshot,
    thresholds: LowThresholdObservations,
    state: &mut ShutdownState,
    shared_state: Option<&SharedAgentState>,
) -> AppResult<()> {
    match *state {
        ShutdownState::Pending(_) if snapshot.line_state == LineState::Online => {
            logger.log(&Event::new(
                EventKind::Info,
                "shutdown cancelled because UPS input power is online",
            ))?;
            *state = ShutdownState::Idle;
            publish_shutdown_state(shared_state, *state);
        }
        _ => {}
    }

    match *state {
        ShutdownState::Idle
            if should_shutdown(snapshot, thresholds.battery, thresholds.runtime) =>
        {
            *state = ShutdownState::Pending(schedule_shutdown(config, logger)?);
            publish_shutdown_state(shared_state, *state);
        }
        ShutdownState::Pending(plan) if Instant::now() >= plan.due_at => {
            if should_shutdown(snapshot, thresholds.battery, thresholds.runtime) {
                match start_shutdown(config, logger, driver) {
                    Ok(()) => {
                        *state = ShutdownState::Started;
                        publish_shutdown_state(shared_state, *state);
                    }
                    Err(err) => {
                        logger.log(&Event::new(
                            EventKind::Info,
                            format!("shutdown execution failed; will retry if thresholds remain low: {err}"),
                        ))?;
                        *state = ShutdownState::Idle;
                        publish_shutdown_state(shared_state, *state);
                    }
                }
            } else {
                logger.log(&Event::new(
                    EventKind::Info,
                    format!(
                        "shutdown cancelled after {} second delay because thresholds recovered",
                        plan.total_delay_secs
                    ),
                ))?;
                *state = ShutdownState::Idle;
                publish_shutdown_state(shared_state, *state);
            }
        }
        _ => {}
    }

    Ok(())
}

fn publish_shutdown_state(shared_state: Option<&SharedAgentState>, state: ShutdownState) {
    let Some(shared_state) = shared_state else {
        return;
    };
    let status = match state {
        ShutdownState::Idle => SharedShutdownStatus::default(),
        ShutdownState::Pending(plan) => SharedShutdownStatus {
            kind: ShutdownStatusKind::Pending,
            scheduled_at_secs: Some(plan.scheduled_at_secs),
            due_at_secs: Some(plan.due_at_secs),
            total_delay_secs: Some(plan.total_delay_secs),
        },
        ShutdownState::Started => SharedShutdownStatus {
            kind: ShutdownStatusKind::Started,
            scheduled_at_secs: None,
            due_at_secs: None,
            total_delay_secs: None,
        },
    };
    shared_state.set_shutdown_status(status);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LowThresholdState {
    consecutive_low_samples: u8,
    confirmed_low: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LowThresholdObservation {
    pub(super) crossed_low: bool,
    pub(super) confirmed_low: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LowThresholdObservations {
    pub(super) battery: LowThresholdObservation,
    pub(super) runtime: LowThresholdObservation,
}

impl LowThresholdState {
    pub(super) fn observe<T: Ord>(
        &mut self,
        current: Option<T>,
        threshold: T,
    ) -> LowThresholdObservation {
        let Some(current) = current else {
            self.consecutive_low_samples = 0;
            self.confirmed_low = false;
            return LowThresholdObservation::default();
        };

        if current > threshold {
            self.consecutive_low_samples = 0;
            self.confirmed_low = false;
            return LowThresholdObservation::default();
        }

        let was_confirmed = self.confirmed_low;
        self.consecutive_low_samples = self
            .consecutive_low_samples
            .saturating_add(1)
            .min(LOW_THRESHOLD_CONFIRMATION_SAMPLES);
        self.confirmed_low = self.consecutive_low_samples >= LOW_THRESHOLD_CONFIRMATION_SAMPLES;

        LowThresholdObservation {
            crossed_low: !was_confirmed && self.confirmed_low,
            confirmed_low: self.confirmed_low,
        }
    }
}

pub(super) fn should_shutdown(
    snapshot: &UpsSnapshot,
    low_battery: LowThresholdObservation,
    low_runtime: LowThresholdObservation,
) -> bool {
    if snapshot.line_state != LineState::OnBattery {
        return false;
    }

    low_battery.confirmed_low || low_runtime.confirmed_low
}

fn schedule_shutdown(config: &AgentConfig, logger: &EventLogger) -> AppResult<PendingShutdown> {
    let request = ShutdownRequest {
        delay_secs: config.shutdown_delay_secs,
        grace_secs: config.shutdown_grace_secs,
        message: "OpenAPC has initiated a system shutdown.".to_string(),
        execute: config.execute_shutdown,
        operation: ShutdownOperation::Halt,
    };

    let total_delay_secs = request.delay_secs.saturating_add(request.grace_secs);
    logger.log(&Event::new(
        EventKind::ShutdownScheduled,
        format!(
            "shutdown scheduled in {} seconds (execute={})",
            total_delay_secs, request.execute
        ),
    ))?;

    let scheduled_at_secs = now_secs();
    Ok(PendingShutdown {
        scheduled_at_secs,
        due_at_secs: scheduled_at_secs.saturating_add(total_delay_secs),
        due_at: Instant::now() + Duration::from_secs(total_delay_secs),
        total_delay_secs,
    })
}

fn start_shutdown<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
) -> AppResult<()> {
    start_shutdown_with_executor(
        config,
        logger,
        driver,
        shutdown::schedule_host_shutdown,
        shutdown::execute_now,
    )
}

pub(super) fn start_shutdown_with_executor<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
    queue_shutdown: impl FnOnce(&ShutdownRequest) -> AppResult<PlannedCommand>,
    execute_shutdown: impl FnOnce(&ShutdownRequest) -> AppResult<PlannedCommand>,
) -> AppResult<()> {
    let request = ShutdownRequest {
        delay_secs: 0,
        grace_secs: config.shutdown_grace_secs,
        message: "OpenAPC has initiated a system shutdown.".to_string(),
        execute: config.execute_shutdown,
        operation: ShutdownOperation::Halt,
    };

    logger.log(&Event::new(
        EventKind::ShutdownStarted,
        format!("shutdown command starting (execute={})", request.execute),
    ))?;

    let planned = queue_shutdown(&request)?;
    logger.log(&Event::new(
        EventKind::Info,
        format!("host shutdown queued: {}", planned.render()),
    ))?;

    schedule_ups_power_off(config, logger, driver)?;

    let planned = execute_shutdown(&request)?;
    logger.log(&Event::new(
        EventKind::Info,
        format!(
            "shutdown command {}: {}",
            if planned.execute {
                "executed"
            } else {
                "dry-run"
            },
            planned.render()
        ),
    ))?;

    Ok(())
}

fn schedule_ups_power_off<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
) -> AppResult<()> {
    if !config.ups_turn_off_on_shutdown {
        return Ok(());
    }

    if !config.execute_shutdown {
        logger.log(&Event::new(
            EventKind::Info,
            "UPS output power-off skipped because shutdown execution is disabled",
        ))?;
        return Ok(());
    }

    match driver.schedule_power_off(config.ups_turn_off_delay_secs) {
        Ok(()) => logger.log(&Event::new(
            EventKind::Info,
            format!(
                "UPS output power-off scheduled in {} seconds",
                config.ups_turn_off_delay_secs
            ),
        ))?,
        Err(err) => logger.log(&Event::new(
            EventKind::Info,
            format!("UPS output power-off request failed: {err}"),
        ))?,
    };

    Ok(())
}
