use std::time::{Duration, Instant};

use crate::config::AgentConfig;
use crate::events::{Event, EventKind, EventLogger};
use crate::notify::NotificationDispatcher;
use crate::shutdown::{self, PlannedCommand, ShutdownOperation, ShutdownRequest};
use crate::ups::{LineState, UpsDriver, UpsSnapshot};
use crate::AppResult;

use super::state::now_secs;
use super::{
    RuntimeCalibrationStatusKind, SharedAgentState, SharedShutdownStatus, ShutdownStatusKind,
};

const LOW_THRESHOLD_CONFIRMATION_SAMPLES: u8 = 2;
const ONLINE_RECOVERY_CONFIRMATION_SAMPLES: u8 = 2;
const COMM_LOSS_SHUTDOWN_RETRY_SECS: u64 = 5;
const SHUTDOWN_NOTIFY_FLUSH_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct ShutdownContext<'a> {
    pub(super) config: &'a AgentConfig,
    pub(super) logger: &'a EventLogger,
    pub(super) dispatcher: &'a NotificationDispatcher,
    pub(super) shared_state: Option<&'a SharedAgentState>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingShutdown {
    scheduled_at_secs: u64,
    due_at_secs: u64,
    due_at: Instant,
    total_delay_secs: u64,
    consecutive_online_samples: u8,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ShutdownState {
    Idle,
    Pending(PendingShutdown),
    Started,
}

pub(super) fn should_suppress_shutdown_for_test(
    snapshot: &UpsSnapshot,
    shared_state: Option<&SharedAgentState>,
) -> bool {
    if let Some(raw) = snapshot.raw_status.as_deref() {
        if raw.contains("ac_present=0") {
            return false;
        }
        if raw.contains("ac_present=1") {
            return true;
        }
    }
    shared_state.is_some_and(|shared| {
        shared.runtime_calibration_status().kind == RuntimeCalibrationStatusKind::Running
    })
}

pub(super) fn update_shutdown_state<D: UpsDriver>(
    context: &ShutdownContext<'_>,
    driver: &mut D,
    snapshot: &UpsSnapshot,
    thresholds: LowThresholdObservations,
    state: &mut ShutdownState,
) -> AppResult<()> {
    if matches!(*state, ShutdownState::Pending(_)) && snapshot.line_state == LineState::Unknown {
        return advance_shutdown_on_comm_loss(context, driver, state);
    }

    let test_suppressed = should_suppress_shutdown_for_test(snapshot, context.shared_state);

    match *state {
        ShutdownState::Pending(mut plan) if snapshot.line_state == LineState::Online => {
            plan.consecutive_online_samples = plan.consecutive_online_samples.saturating_add(1);
            if plan.consecutive_online_samples >= ONLINE_RECOVERY_CONFIRMATION_SAMPLES {
                context.logger.log_best_effort(&Event::new(
                    EventKind::Info,
                    "shutdown cancelled because UPS input power is online",
                ));
                *state = ShutdownState::Idle;
                publish_shutdown_state(context.shared_state, *state);
            } else {
                *state = ShutdownState::Pending(plan);
            }
        }
        ShutdownState::Pending(mut plan) if snapshot.line_state == LineState::OnBattery => {
            if plan.consecutive_online_samples != 0 {
                plan.consecutive_online_samples = 0;
                *state = ShutdownState::Pending(plan);
            }
        }
        ShutdownState::Started if snapshot.line_state == LineState::Online => {
            if context.config.execute_shutdown {
                match shutdown::cancel_host_shutdown(true) {
                    Ok(planned) => context.logger.log_best_effort(&Event::new(
                        EventKind::Info,
                        format!("cancelled pending host shutdown: {}", planned.render()),
                    )),
                    Err(err) => context.logger.log_best_effort(&Event::new(
                        EventKind::Info,
                        format!("failed to cancel host shutdown after power returned: {err}"),
                    )),
                }
            }
            context.logger.log_best_effort(&Event::new(
                EventKind::Info,
                "UPS input power returned online after shutdown sequence; resetting shutdown state",
            ));
            *state = ShutdownState::Idle;
            publish_shutdown_state(context.shared_state, *state);
        }
        _ => {}
    }

    match *state {
        ShutdownState::Idle
            if !test_suppressed
                && should_shutdown(snapshot, thresholds.battery, thresholds.runtime) =>
        {
            *state = ShutdownState::Pending(schedule_shutdown(context, snapshot));
            publish_shutdown_state(context.shared_state, *state);
        }
        ShutdownState::Pending(plan)
            if Instant::now() >= plan.due_at && snapshot.line_state != LineState::Online =>
        {
            if !test_suppressed && should_shutdown(snapshot, thresholds.battery, thresholds.runtime)
            {
                match start_shutdown(context, driver, Some(snapshot)) {
                    Ok(()) => {
                        *state = ShutdownState::Started;
                        publish_shutdown_state(context.shared_state, *state);
                    }
                    Err(err) => {
                        context.logger.log_best_effort(&Event::new(
                            EventKind::Info,
                            format!(
                                "shutdown execution failed; will retry in {COMM_LOSS_SHUTDOWN_RETRY_SECS}s if thresholds remain low: {err}"
                            ),
                        ));
                        let now = Instant::now();
                        let retry_delay = Duration::from_secs(COMM_LOSS_SHUTDOWN_RETRY_SECS);
                        *state = ShutdownState::Pending(PendingShutdown {
                            due_at: now.checked_add(retry_delay).unwrap_or(now),
                            due_at_secs: now_secs().saturating_add(COMM_LOSS_SHUTDOWN_RETRY_SECS),
                            ..plan
                        });
                        publish_shutdown_state(context.shared_state, *state);
                    }
                }
            } else {
                context.logger.log_best_effort(&Event::new(
                    EventKind::Info,
                    format!(
                        "shutdown cancelled after {} second delay because thresholds recovered",
                        plan.total_delay_secs
                    ),
                ));
                *state = ShutdownState::Idle;
                publish_shutdown_state(context.shared_state, *state);
            }
        }
        _ => {}
    }

    Ok(())
}

pub(super) fn advance_shutdown_on_comm_loss<D: UpsDriver>(
    context: &ShutdownContext<'_>,
    driver: &mut D,
    state: &mut ShutdownState,
) -> AppResult<()> {
    let ShutdownState::Pending(plan) = *state else {
        return Ok(());
    };
    if Instant::now() < plan.due_at {
        return Ok(());
    }

    context.logger.log_best_effort(&Event::new(
        EventKind::Info,
        "UPS communication lost while shutdown is pending and due; executing scheduled shutdown",
    ));
    match start_shutdown(context, driver, None) {
        Ok(()) => {
            *state = ShutdownState::Started;
            publish_shutdown_state(context.shared_state, *state);
        }
        Err(err) => {
            context.logger.log_best_effort(&Event::new(
                EventKind::Info,
                format!(
                    "shutdown execution failed during communication loss; retrying in {COMM_LOSS_SHUTDOWN_RETRY_SECS}s: {err}"
                ),
            ));
            let now = Instant::now();
            let retry_delay = Duration::from_secs(COMM_LOSS_SHUTDOWN_RETRY_SECS);
            *state = ShutdownState::Pending(PendingShutdown {
                due_at: now.checked_add(retry_delay).unwrap_or(now),
                due_at_secs: now_secs().saturating_add(COMM_LOSS_SHUTDOWN_RETRY_SECS),
                ..plan
            });
            publish_shutdown_state(context.shared_state, *state);
        }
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
    pub(super) fn reset(&mut self) {
        self.consecutive_low_samples = 0;
        self.confirmed_low = false;
    }

    #[cfg(test)]
    pub(super) fn observe<T: Ord + Copy>(
        &mut self,
        current: Option<T>,
        threshold: T,
    ) -> LowThresholdObservation {
        self.observe_with_hysteresis(current, threshold, threshold)
    }

    pub(super) fn observe_with_hysteresis<T: Ord + Copy>(
        &mut self,
        current: Option<T>,
        threshold: T,
        recovery_threshold: T,
    ) -> LowThresholdObservation {
        let Some(current) = current else {
            if !self.confirmed_low {
                self.consecutive_low_samples = 0;
                return LowThresholdObservation::default();
            }
            return LowThresholdObservation {
                crossed_low: false,
                confirmed_low: true,
            };
        };

        let clear_above = if self.confirmed_low {
            recovery_threshold.max(threshold)
        } else {
            threshold
        };
        if current > clear_above {
            self.consecutive_low_samples = 0;
            self.confirmed_low = false;
            return LowThresholdObservation::default();
        }

        if current > threshold && self.confirmed_low {
            return LowThresholdObservation {
                crossed_low: false,
                confirmed_low: true,
            };
        }

        if current > threshold {
            self.consecutive_low_samples = 0;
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

fn schedule_shutdown(context: &ShutdownContext<'_>, snapshot: &UpsSnapshot) -> PendingShutdown {
    let request = ShutdownRequest {
        delay_secs: context.config.shutdown_delay_secs,
        grace_secs: context.config.shutdown_grace_secs,
        message: "OpenAPC has initiated a system shutdown.".to_string(),
        execute: context.config.execute_shutdown,
        operation: ShutdownOperation::Halt,
    };

    let total_delay_secs = request.delay_secs.saturating_add(request.grace_secs);
    let event = Event::new(
        EventKind::ShutdownScheduled,
        format!(
            "shutdown scheduled in {} seconds (execute={})",
            total_delay_secs, request.execute
        ),
    );
    context.logger.log_best_effort(&event);
    context.dispatcher.dispatch_event(&event, Some(snapshot));

    let scheduled_at_secs = now_secs();
    let now = Instant::now();
    PendingShutdown {
        scheduled_at_secs,
        due_at_secs: scheduled_at_secs.saturating_add(total_delay_secs),
        due_at: now
            .checked_add(Duration::from_secs(total_delay_secs))
            .unwrap_or(now),
        total_delay_secs,
        consecutive_online_samples: 0,
    }
}

fn start_shutdown<D: UpsDriver>(
    context: &ShutdownContext<'_>,
    driver: &mut D,
    snapshot: Option<&UpsSnapshot>,
) -> AppResult<()> {
    start_shutdown_with_shared_state(
        context.config,
        context.logger,
        context.dispatcher,
        context.shared_state,
        snapshot,
        driver,
        shutdown::schedule_host_shutdown,
        shutdown::execute_now,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) fn start_shutdown_with_executor<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    dispatcher: &NotificationDispatcher,
    snapshot: Option<&UpsSnapshot>,
    driver: &mut D,
    queue_shutdown: impl FnOnce(&ShutdownRequest) -> AppResult<PlannedCommand>,
    execute_shutdown: impl FnOnce(&ShutdownRequest) -> AppResult<PlannedCommand>,
) -> AppResult<()> {
    start_shutdown_with_shared_state(
        config,
        logger,
        dispatcher,
        None,
        snapshot,
        driver,
        queue_shutdown,
        execute_shutdown,
    )
}

#[allow(clippy::too_many_arguments)]
fn start_shutdown_with_shared_state<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    dispatcher: &NotificationDispatcher,
    shared_state: Option<&SharedAgentState>,
    snapshot: Option<&UpsSnapshot>,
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

    let event = Event::new(
        EventKind::ShutdownStarted,
        format!("shutdown command starting (execute={})", request.execute),
    );
    logger.log_best_effort(&event);
    dispatcher.dispatch_event(&event, snapshot);
    if config.execute_shutdown {
        let _ = dispatcher.flush(SHUTDOWN_NOTIFY_FLUSH_TIMEOUT);
    }

    let planned = queue_shutdown(&request)?;
    logger.log_best_effort(&Event::new(
        EventKind::Info,
        format!("host shutdown queued: {}", planned.render()),
    ));

    schedule_ups_power_off(config, logger, shared_state, driver);

    match execute_shutdown(&request) {
        Ok(planned) => logger.log_best_effort(&Event::new(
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
        )),
        Err(err) => {
            logger.log_best_effort(&Event::new(
                EventKind::Info,
                format!("immediate shutdown command failed after queuing host shutdown: {err}"),
            ));
        }
    }

    Ok(())
}

fn schedule_ups_power_off<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    shared_state: Option<&SharedAgentState>,
    driver: &mut D,
) {
    if !config.ups_turn_off_on_shutdown {
        return;
    }

    if !config.execute_shutdown {
        logger.log_best_effort(&Event::new(
            EventKind::Info,
            "UPS output power-off skipped because shutdown execution is disabled",
        ));
        return;
    }

    let power_off_result = {
        let _hw_guard = shared_state.map(SharedAgentState::lock_hardware);
        driver.schedule_power_off(config.ups_turn_off_delay_secs)
    };
    match power_off_result {
        Ok(()) => logger.log_best_effort(&Event::new(
            EventKind::Info,
            format!(
                "UPS output power-off scheduled in {} seconds",
                config.ups_turn_off_delay_secs
            ),
        )),
        Err(err) => logger.log_best_effort(&Event::new(
            EventKind::Info,
            format!("UPS output power-off request failed: {err}"),
        )),
    }
}
