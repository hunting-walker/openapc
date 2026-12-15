use std::thread;
use std::time::{Duration, Instant};

use crate::config::AgentConfig;
use crate::events::{Event, EventKind, EventLogger};
use crate::notify::{NotificationDispatcher, Notifier, NotifyTarget};
use crate::ups::{
    format_device_conflict_message, format_device_conflict_resolved_message,
    normalize_device_conflicts, DeviceConflictProcess, LineState, UpsDriver, UpsSnapshot,
};
use crate::AppResult;

use super::shutdown_policy::{
    advance_shutdown_on_comm_loss, update_shutdown_state, LowThresholdObservations,
    LowThresholdState, ShutdownContext, ShutdownState,
};
use super::SharedAgentState;

pub fn run_agent<D: UpsDriver>(
    config: AgentConfig,
    driver: D,
    logger: EventLogger,
    notifier: Notifier,
    notify_target: NotifyTarget,
    once: bool,
) -> AppResult<()> {
    run_agent_with_state(
        config,
        driver,
        logger,
        notifier,
        notify_target,
        once,
        None,
        NotificationDispatcher::disabled(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_agent_with_state<D: UpsDriver>(
    config: AgentConfig,
    mut driver: D,
    logger: EventLogger,
    notifier: Notifier,
    notify_target: NotifyTarget,
    once: bool,
    shared_state: Option<SharedAgentState>,
    dispatcher: NotificationDispatcher,
) -> AppResult<()> {
    let mut shutdown_state = ShutdownState::Idle;
    let mut previous: Option<UpsSnapshot> = None;
    let mut previous_line_state: Option<LineState> = None;
    let mut low_battery_state = LowThresholdState::default();
    let mut low_runtime_state = LowThresholdState::default();
    let mut conflict_tracker = DeviceConflictTracker::default();

    logger.log_best_effort(&Event::new(
        EventKind::Info,
        format!("openapc-agent started with {} UPS driver", driver.name()),
    ));

    loop {
        if should_stop(shared_state.as_ref()) {
            break;
        }
        let current_config = shared_state
            .as_ref()
            .map(SharedAgentState::config)
            .unwrap_or_else(|| config.clone());
        let current_notify_target = if shared_state.is_some() {
            notify_target_for_config(&current_config)
        } else {
            notify_target.clone()
        };

        let snapshot_result = {
            let _hw_guard = shared_state.as_ref().map(SharedAgentState::lock_hardware);
            driver.snapshot()
        };
        let snapshot = match snapshot_result {
            Ok(snapshot) => snapshot,
            Err(err) => {
                conflict_tracker.reset_check_timer();
                let message = format!("UPS snapshot failed: {err}");
                if let Some(shared_state) = &shared_state {
                    shared_state.set_communication_lost(driver.name(), &message);
                }
                let state_context = StateEventContext {
                    config: &current_config,
                    logger: &logger,
                    notifier: &notifier,
                    notify_target: &current_notify_target,
                    dispatcher: &dispatcher,
                };
                emit_line_state_event(
                    &state_context,
                    &mut previous_line_state,
                    LineState::Unknown,
                    None,
                    message,
                )?;
                advance_shutdown_on_comm_loss(
                    &ShutdownContext {
                        config: &current_config,
                        logger: &logger,
                        dispatcher: &dispatcher,
                        shared_state: shared_state.as_ref(),
                    },
                    &mut driver,
                    &mut shutdown_state,
                )?;
                if once {
                    return Err(err);
                }
                if sleep_interruptibly(
                    Duration::from_secs(current_config.poll_interval_secs),
                    shared_state.as_ref(),
                ) {
                    break;
                }
                continue;
            }
        };

        let check_now = Instant::now();
        if conflict_tracker.should_check(check_now) {
            let device_path = driver
                .device_path()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| driver.name().to_string());
            let conflicts = driver.device_conflicts();
            conflict_tracker.observe(
                &DeviceConflictContext {
                    logger: &logger,
                    dispatcher: &dispatcher,
                    shared_state: shared_state.as_ref(),
                },
                &device_path,
                conflicts,
                Some(&snapshot),
                check_now,
            )?;
        }

        if let Some(shared_state) = &shared_state {
            shared_state.set_snapshot(driver.name(), &snapshot);
        }

        let (low_battery, low_runtime) =
            if snapshot.line_state == LineState::OnBattery && !is_ac_present_discharge(&snapshot) {
                let battery_recovery = current_config
                    .low_battery_percent
                    .saturating_add(LOW_BATTERY_RECOVERY_HYSTERESIS_PERCENT)
                    .min(100);
                let runtime_recovery = current_config
                    .low_runtime_secs
                    .saturating_add(LOW_RUNTIME_RECOVERY_HYSTERESIS_SECS);
                (
                    low_battery_state.observe_with_hysteresis(
                        snapshot.battery_capacity_percent,
                        current_config.low_battery_percent,
                        battery_recovery,
                    ),
                    low_runtime_state.observe_with_hysteresis(
                        snapshot.runtime_remaining_secs,
                        current_config.low_runtime_secs,
                        runtime_recovery,
                    ),
                )
            } else {
                (Default::default(), Default::default())
            };
        let thresholds = LowThresholdObservations {
            battery: low_battery,
            runtime: low_runtime,
        };

        emit_state_events(
            &StateEventContext {
                config: &current_config,
                logger: &logger,
                notifier: &notifier,
                notify_target: &current_notify_target,
                dispatcher: &dispatcher,
            },
            previous.as_ref(),
            &mut previous_line_state,
            thresholds,
            &snapshot,
        )?;

        update_shutdown_state(
            &ShutdownContext {
                config: &current_config,
                logger: &logger,
                dispatcher: &dispatcher,
                shared_state: shared_state.as_ref(),
            },
            &mut driver,
            &snapshot,
            thresholds,
            &mut shutdown_state,
        )?;
        if snapshot.line_state == LineState::Online
            && !matches!(shutdown_state, ShutdownState::Pending(_))
        {
            low_battery_state.reset();
            low_runtime_state.reset();
        }

        previous = Some(snapshot);

        if once {
            break;
        }

        if sleep_interruptibly(
            Duration::from_secs(current_config.poll_interval_secs),
            shared_state.as_ref(),
        ) {
            break;
        }
    }

    if should_stop(shared_state.as_ref()) {
        if let Some(shared_state) = &shared_state {
            shared_state.request_stop();
            shared_state.flush_history();
        }
        logger.log_best_effort(&Event::new(EventKind::Info, "openapc-agent stopping"));
    }

    Ok(())
}

const STOP_POLL_SLICE: Duration = Duration::from_millis(200);
const DEVICE_CONFLICT_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const LOW_BATTERY_RECOVERY_HYSTERESIS_PERCENT: u8 = 3;
const LOW_RUNTIME_RECOVERY_HYSTERESIS_SECS: u64 = 30;

fn is_ac_present_discharge(snapshot: &UpsSnapshot) -> bool {
    snapshot
        .raw_status
        .as_deref()
        .is_some_and(|raw| raw.contains("ac_present=1"))
}

pub(super) struct DeviceConflictContext<'a> {
    pub(super) logger: &'a EventLogger,
    pub(super) dispatcher: &'a NotificationDispatcher,
    pub(super) shared_state: Option<&'a SharedAgentState>,
}

#[derive(Debug, Default)]
pub(super) struct DeviceConflictTracker {
    last_checked_at: Option<Instant>,
    active_conflicts: Vec<DeviceConflictProcess>,
    last_device_path: Option<String>,
}

impl DeviceConflictTracker {
    pub(super) fn should_check(&self, now: Instant) -> bool {
        self.last_checked_at
            .map(|prev| now.saturating_duration_since(prev) >= DEVICE_CONFLICT_CHECK_INTERVAL)
            .unwrap_or(true)
    }

    pub(super) fn reset_check_timer(&mut self) {
        self.last_checked_at = None;
    }

    pub(super) fn observe(
        &mut self,
        context: &DeviceConflictContext<'_>,
        device_path: &str,
        conflicts: Vec<DeviceConflictProcess>,
        snapshot: Option<&UpsSnapshot>,
        now: Instant,
    ) -> AppResult<()> {
        self.last_checked_at = Some(now);
        let conflicts = normalize_device_conflicts(conflicts);
        if conflicts == self.active_conflicts {
            return Ok(());
        }

        if !conflicts.is_empty() {
            self.active_conflicts = conflicts.clone();
            self.last_device_path = Some(device_path.to_string());
            if let Some(shared_state) = context.shared_state {
                shared_state.set_device_conflicts(conflicts.clone());
            }
            let event = Event::new(
                EventKind::DeviceConflict,
                format_device_conflict_message(device_path, &conflicts),
            );
            context.logger.log_best_effort(&event);
            context.dispatcher.dispatch_event(&event, snapshot);
        } else {
            let previous_path = self.last_device_path.take();
            let resolved_path = if !device_path.is_empty() {
                device_path
            } else {
                previous_path.as_deref().unwrap_or("UPS")
            };
            self.active_conflicts.clear();
            if let Some(shared_state) = context.shared_state {
                shared_state.set_device_conflicts(Vec::new());
            }
            context.logger.log_best_effort(&Event::new(
                EventKind::Info,
                format_device_conflict_resolved_message(resolved_path),
            ));
        }

        Ok(())
    }
}

fn should_stop(shared_state: Option<&SharedAgentState>) -> bool {
    crate::agent::is_process_stop_requested()
        || shared_state.is_some_and(SharedAgentState::is_stop_requested)
}

fn sleep_interruptibly(total: Duration, shared_state: Option<&SharedAgentState>) -> bool {
    if total.is_zero() {
        return should_stop(shared_state);
    }
    let now = Instant::now();
    let Some(deadline) = now.checked_add(total) else {
        return should_stop(shared_state);
    };
    loop {
        if should_stop(shared_state) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        thread::sleep((deadline - now).min(STOP_POLL_SLICE));
    }
}

fn notify_target_for_config(config: &AgentConfig) -> NotifyTarget {
    if config.notify_all {
        NotifyTarget::All
    } else {
        NotifyTarget::Users(Vec::new())
    }
}

pub(super) struct StateEventContext<'a> {
    pub(super) config: &'a AgentConfig,
    pub(super) logger: &'a EventLogger,
    pub(super) notifier: &'a Notifier,
    pub(super) notify_target: &'a NotifyTarget,
    pub(super) dispatcher: &'a NotificationDispatcher,
}

pub(super) fn emit_state_events(
    context: &StateEventContext<'_>,
    previous: Option<&UpsSnapshot>,
    previous_line_state: &mut Option<LineState>,
    thresholds: LowThresholdObservations,
    current: &UpsSnapshot,
) -> AppResult<()> {
    emit_line_state_event(
        context,
        previous_line_state,
        current.line_state,
        Some(current),
        "UPS line state is unknown",
    )?;

    if thresholds.battery.crossed_low {
        let event = Event::new(
            EventKind::LowBattery,
            format!(
                "UPS battery capacity is {}%",
                current.battery_capacity_percent.unwrap_or(0)
            ),
        );
        context.logger.log_best_effort(&event);
        context.dispatcher.dispatch_event(&event, Some(current));
    }

    if thresholds.runtime.crossed_low {
        let event = Event::new(
            EventKind::RuntimeLow,
            format!(
                "UPS runtime remaining is {} seconds",
                current.runtime_remaining_secs.unwrap_or(0)
            ),
        );
        context.logger.log_best_effort(&event);
        context.dispatcher.dispatch_event(&event, Some(current));
    }

    if crossed_upper_percent_threshold(
        previous.and_then(|snapshot| snapshot.load_percent),
        current.load_percent,
        context.config.output_load_threshold_percent,
    ) {
        let event = Event::new(
            EventKind::OutputLoadHigh,
            format!(
                "UPS output load is {}%; event threshold is >{}%",
                current.load_percent.unwrap_or(0),
                context.config.output_load_threshold_percent
            ),
        );
        context.logger.log_best_effort(&event);
        context.dispatcher.dispatch_event(&event, Some(current));
    }

    Ok(())
}

pub(super) fn emit_line_state_event(
    context: &StateEventContext<'_>,
    previous_line_state: &mut Option<LineState>,
    current_line_state: LineState,
    snapshot: Option<&UpsSnapshot>,
    unknown_message: impl Into<String>,
) -> AppResult<()> {
    if previous_line_state
        .map(|line_state| line_state == current_line_state)
        .unwrap_or(false)
    {
        return Ok(());
    }

    let was_previous = *previous_line_state;
    *previous_line_state = Some(current_line_state);
    match current_line_state {
        LineState::Online => {
            let event = Event::new(EventKind::Online, "UPS input power is online");
            context.logger.log_best_effort(&event);
            if matches!(
                was_previous,
                Some(LineState::OnBattery | LineState::Unknown)
            ) {
                context.dispatcher.dispatch_event(&event, snapshot);
            }
        }
        LineState::OnBattery => {
            let event = Event::new(EventKind::OnBattery, "UPS is running on battery");
            context.logger.log_best_effort(&event);
            let _ = context
                .notifier
                .notify(context.notify_target, "OpenAPC", &event.message);
            context.dispatcher.dispatch_event(&event, snapshot);
        }
        LineState::Unknown => {
            let event = Event::new(EventKind::CommunicationLost, unknown_message);
            context.logger.log_best_effort(&event);
            context.dispatcher.dispatch_event(&event, snapshot);
        }
    }

    Ok(())
}

pub(super) fn crossed_upper_percent_threshold(
    previous: Option<u8>,
    current: Option<u8>,
    threshold: u8,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    if current <= threshold {
        return false;
    }
    previous.map(|value| value <= threshold).unwrap_or(true)
}
