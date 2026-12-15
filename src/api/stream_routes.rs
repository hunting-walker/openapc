use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::agent::AgentUpdate;
use crate::events::EventHistoryUpdate;

use super::config_routes::ConfigResponse;
use super::event_routes::EventResponse;
use super::health::{build_health_response, HealthResponse};
use super::ups_routes::{build_snapshot_response, HistoryPoint, SnapshotResponse};
use super::ApiState;

const SSE_QUEUE_CAPACITY: usize = 32;
const SSE_KEEP_ALIVE_SECS: u64 = 20;
const HEALTH_STALE_CHECK_SECS: u64 = 5;
const MAX_CONCURRENT_SSE_STREAMS: usize = 64;

static ACTIVE_SSE_STREAMS: AtomicUsize = AtomicUsize::new(0);

struct SseStreamGuard;

impl SseStreamGuard {
    fn try_acquire() -> Option<Self> {
        let mut current = ACTIVE_SSE_STREAMS.load(Ordering::Relaxed);
        loop {
            if current >= MAX_CONCURRENT_SSE_STREAMS {
                return None;
            }
            match ACTIVE_SSE_STREAMS.compare_exchange_weak(
                current,
                current + 1,
                Ordering::SeqCst,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self),
                Err(observed) => current = observed,
            }
        }
    }
}

impl Drop for SseStreamGuard {
    fn drop(&mut self) {
        ACTIVE_SSE_STREAMS.fetch_sub(1, Ordering::SeqCst);
    }
}

struct ReceiverStream<T>(mpsc::Receiver<T>);

impl<T> Stream for ReceiverStream<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

#[derive(Serialize)]
struct StreamSnapshotPayload {
    health: HealthResponse,
    snapshot: Option<SnapshotResponse>,
    history_point: Option<HistoryPoint>,
}

#[derive(Serialize)]
struct StreamHealthPayload {
    health: HealthResponse,
}

#[derive(Serialize)]
struct StreamConfigPayload {
    config: ConfigResponse,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StreamEventsPayload {
    Added { event: EventResponse },
    ReadChanged { id: String, read: bool },
    AllRead,
    Deleted { id: String },
    Cleared,
}

#[derive(Serialize)]
struct StreamResyncPayload {
    reason: &'static str,
}

pub(super) async fn stream_updates(State(state): State<Arc<ApiState>>) -> Response {
    let Some(stream_guard) = SseStreamGuard::try_acquire() else {
        return super::ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "too many active SSE connections",
        )
        .into_response();
    };
    let mut agent_rx = state.shared_state.subscribe_updates();
    let mut event_rx = state.shared_state.event_history().subscribe();
    let mut stop_rx = state.shared_state.subscribe_stop();
    let (tx, rx) = mpsc::channel::<Result<SseEvent, Infallible>>(SSE_QUEUE_CAPACITY);

    tokio::spawn(async move {
        let _stream_guard = stream_guard;
        let mut last_health_status = build_health_response(&state).status;
        let mut stale_tick = tokio::time::interval(Duration::from_secs(HEALTH_STALE_CHECK_SECS));
        stale_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        stale_tick.tick().await;

        loop {
            if *stop_rx.borrow() {
                break;
            }
            tokio::select! {
                _ = tx.closed() => break,
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() {
                        break;
                    }
                }
                result = agent_rx.recv() => match result {
                    Ok(AgentUpdate::SnapshotUpdated { history_point }) => {
                        let health = build_health_response(&state);
                        last_health_status = health.status.clone();
                        let payload = StreamSnapshotPayload {
                            health,
                            snapshot: build_snapshot_response(&state),
                            history_point: history_point.map(HistoryPoint::from_snapshot),
                        };
                        if !send_sse_json(&tx, "snapshot", &payload).await {
                            break;
                        }
                    }
                    Ok(AgentUpdate::HealthUpdated) => {
                        let health = build_health_response(&state);
                        last_health_status = health.status.clone();
                        if !send_sse_json(&tx, "health", &StreamHealthPayload { health }).await {
                            break;
                        }
                    }
                    Ok(AgentUpdate::ConfigUpdated) => {
                        let payload = StreamConfigPayload {
                            config: ConfigResponse::from_config(&state.config()),
                        };
                        if !send_sse_json(&tx, "config", &payload).await {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        if !send_sse_json(&tx, "resync", &StreamResyncPayload { reason: "lagged" }).await {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                },
                result = event_rx.recv() => match result {
                    Ok(update) => {
                        let payload = match update {
                            EventHistoryUpdate::Added(event) => {
                                let read = state.shared_state.event_history().is_read(&event);
                                StreamEventsPayload::Added {
                                    event: EventResponse::from_event(&event, read),
                                }
                            }
                            EventHistoryUpdate::ReadChanged { id, read } => {
                                StreamEventsPayload::ReadChanged { id, read }
                            }
                            EventHistoryUpdate::AllRead => StreamEventsPayload::AllRead,
                            EventHistoryUpdate::Deleted { id } => {
                                StreamEventsPayload::Deleted { id }
                            }
                            EventHistoryUpdate::Cleared => StreamEventsPayload::Cleared,
                        };
                        if !send_sse_json(&tx, "events", &payload).await {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        if !send_sse_json(&tx, "resync", &StreamResyncPayload { reason: "lagged" }).await {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                },
                _ = stale_tick.tick() => {
                    let health = build_health_response(&state);
                    if health.status != last_health_status {
                        last_health_status = health.status.clone();
                        if !send_sse_json(&tx, "health", &StreamHealthPayload { health }).await {
                            break;
                        }
                    }
                }
            }
        }
    });

    let sse = Sse::new(ReceiverStream(rx)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(SSE_KEEP_ALIVE_SECS))
            .text("keep-alive"),
    );
    let mut response = sse.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}

async fn send_sse_json<T: Serialize>(
    tx: &mpsc::Sender<Result<SseEvent, Infallible>>,
    event_name: &'static str,
    payload: &T,
) -> bool {
    let Ok(event) = SseEvent::default().event(event_name).json_data(payload) else {
        return true;
    };
    tx.send(Ok(event)).await.is_ok()
}
