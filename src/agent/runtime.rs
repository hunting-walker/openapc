use std::thread;
use std::time::Duration;

use crate::config::AgentConfig;
use crate::events::{Event, EventKind, EventLogger};
use crate::notify::{Notifier, NotifyTarget};
use crate::ups::{LineState, UpsDriver, UpsSnapshot};
use crate::AppResult;

use super::shutdown_policy::{
    update_shutdown_state, LowThresholdObservations, LowThresholdState, ShutdownState,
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
    run_agent_with_state(config, driver, logger, notifier, notify_target, once, None)
}

pub(super) fn run_agent_with_state<D: UpsDriver>(
    config: AgentConfig,
    mut driver: D,
    logger: EventLogger,
    notifier: Notifier,
    notify_target: NotifyTarget,
    once: bool,
    shared_state: Option<SharedAgentState>,
) -> AppResult<()> {
    let mut shutdown_state = ShutdownState::Idle;
    let mut previous: Option<UpsSnapshot> = None;
    let mut previous_line_state: Option<LineState> = None;
    let mut low_battery_state = LowThresholdState::default();
    let mut low_runtime_state = LowThresholdState::default();

    logger.log(&Event::new(
        EventKind::Info,
        format!("openapc-agent started with {} UPS driver", driver.name()),
    ))?;

    loop {
        let current_config = shared_state
            .as_ref()
            .map(SharedAgentState::config)
            .unwrap_or_else(|| config.clone());
        let current_notify_target = if shared_state.is_some() {
            notify_target_for_config(&current_config)
        } else {
            notify_target.clone()
        };

        let snapshot = match driver.snapshot() {
            Ok(snapshot) => snapshot,
            Err(err) => {
                let message = format!("UPS snapshot failed: {err}");
                if let Some(shared_state) = &shared_state {
                    shared_state.set_communication_lost(driver.name(), &message);
                }
                emit_line_state_event(
                    &logger,
                    &notifier,
                    &current_notify_target,
                    &mut previous_line_state,
                    LineState::Unknown,
                    message,
                )?;
                if once {
                    return Err(err);
                }
                thread::sleep(Duration::from_secs(current_config.poll_interval_secs));
                continue;
            }
        };

        if let Some(shared_state) = &shared_state {
            shared_state.set_snapshot(driver.name(), &snapshot);
        }

        let low_battery = low_battery_state.observe(
            snapshot.battery_capacity_percent,
            current_config.low_battery_percent,
        );
        let low_runtime = low_runtime_state.observe(
            snapshot.runtime_remaining_secs,
            current_config.low_runtime_secs,
        );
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
            },
            previous.as_ref(),
            &mut previous_line_state,
            thresholds,
            &snapshot,
        )?;

        update_shutdown_state(
            &current_config,
            &logger,
            &mut driver,
            &snapshot,
            thresholds,
            &mut shutdown_state,
            shared_state.as_ref(),
        )?;

        previous = Some(snapshot);

        if once {
            break;
        }

        thread::sleep(Duration::from_secs(current_config.poll_interval_secs));
    }

    Ok(())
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
}

pub(super) fn emit_state_events(
    context: &StateEventContext<'_>,
    previous: Option<&UpsSnapshot>,
    previous_line_state: &mut Option<LineState>,
    thresholds: LowThresholdObservations,
    current: &UpsSnapshot,
) -> AppResult<()> {
    emit_line_state_event(
        context.logger,
        context.notifier,
        context.notify_target,
        previous_line_state,
        current.line_state,
        "UPS line state is unknown",
    )?;

    if thresholds.battery.crossed_low {
        context.logger.log(&Event::new(
            EventKind::LowBattery,
            format!(
                "UPS battery capacity is {}%",
                current.battery_capacity_percent.unwrap_or(0)
            ),
        ))?;
    }

    if thresholds.runtime.crossed_low {
        context.logger.log(&Event::new(
            EventKind::RuntimeLow,
            format!(
                "UPS runtime remaining is {} seconds",
                current.runtime_remaining_secs.unwrap_or(0)
            ),
        ))?;
    }

    if crossed_upper_percent_threshold(
        previous.and_then(|snapshot| snapshot.load_percent),
        current.load_percent,
        context.config.output_load_threshold_percent,
    ) {
        context.logger.log(&Event::new(
            EventKind::OutputLoadHigh,
            format!(
                "UPS output load is {}%; event threshold is >{}%",
                current.load_percent.unwrap_or(0),
                context.config.output_load_threshold_percent
            ),
        ))?;
    }

    Ok(())
}

pub(super) fn emit_line_state_event(
    logger: &EventLogger,
    notifier: &Notifier,
    notify_target: &NotifyTarget,
    previous_line_state: &mut Option<LineState>,
    current_line_state: LineState,
    unknown_message: impl Into<String>,
) -> AppResult<()> {
    if previous_line_state
        .map(|line_state| line_state == current_line_state)
        .unwrap_or(false)
    {
        return Ok(());
    }

    *previous_line_state = Some(current_line_state);
    match current_line_state {
        LineState::Online => {
            let event = Event::new(EventKind::Online, "UPS input power is online");
            logger.log(&event)?;
        }
        LineState::OnBattery => {
            let event = Event::new(EventKind::OnBattery, "UPS is running on battery");
            logger.log(&event)?;
            let _ = notifier.notify(notify_target, "OpenAPC", &event.message);
        }
        LineState::Unknown => {
            let event = Event::new(EventKind::CommunicationLost, unknown_message);
            logger.log(&event)?;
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
