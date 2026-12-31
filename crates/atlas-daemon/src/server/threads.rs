// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The routes of the conversation and of what hangs from it: messages, channels, cards, tasks and deliveries.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::contract::{
    ApproveDeliveryInput, AwaitingInput, CardAnswerInput, CatalogueDecisionInput, ChangeHabitInput, ChannelTitleInput,
    CreateChannelInput, CreateHabitInput, CreateTaskInput, DeliveryFileQuery, DeliveryPicturesQuery, DeliveryRef,
    DiscussionView, MergeDeliveriesInput, MergeOptionsInput, MessageKind, MessageRole, OnboardingInput,
    PostMessageInput, SettingInput, TaskCommentInput, TaskDecision, ThreadAnswerInput, TriageInput, VerdictInput,
};
use crate::error::{Error, Result};
use crate::language::tr;
use crate::orchestrator::ThreadId;
use crate::service::ThreadMessage;
use crate::store::MessageExtras;

use super::{AppState, ServerDeps, done, failure, internal, parse_body};

/// The user applies or refuses the change to the catalogue a message of the orchestrator proposes.
pub(super) async fn decide_catalogue_change(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let input: CatalogueDecisionInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.decide_catalogue_change(&id, input.decision) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn reset_orchestrator(State(state): State<AppState>) -> Response {
    match state.orchestrator.reset() {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::CONFLICT),
    }
}

/// The user gives up the request under way.
pub(super) async fn stop_orchestrator_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.orchestrator.stop_run(&id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::CONFLICT),
    }
}

/// The user takes back a message that waits its turn.
pub(super) async fn withdraw_message(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.orchestrator.withdraw(&id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::CONFLICT),
    }
}

#[derive(Deserialize)]
pub(super) struct ThreadQuery {
    /// The oldest message the client holds, to read the page before it.
    before: Option<String>,
}

fn thread_page(state: &ServerDeps, thread: ThreadId, query: &ThreadQuery) -> Response {
    match state.orchestrator.thread(&thread, query.before.as_deref()) {
        Ok(page) => axum::Json(page).into_response(),
        Err(error) => failure(error, StatusCode::NOT_FOUND),
    }
}

pub(super) async fn get_main_thread(State(state): State<AppState>, Query(query): Query<ThreadQuery>) -> Response {
    thread_page(&state, None, &query)
}

pub(super) async fn get_channel_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ThreadQuery>,
) -> Response {
    thread_page(&state, Some(id), &query)
}

pub(super) async fn get_archived_channels(State(state): State<AppState>) -> Response {
    state
        .service
        .channel_views(true)
        .map_or_else(internal, |channels| axum::Json(channels).into_response())
}

pub(super) async fn write_task(State(state): State<AppState>, body: Bytes) -> Response {
    let input: CreateTaskInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.write_task(&input.text) {
        Ok(task) => (StatusCode::CREATED, axum::Json(task)).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn comment_task(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: TaskCommentInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.comment_task(&id, &input.text))
}

pub(super) async fn decide_task(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let decision: TaskDecision = match parse_body(&body, Ok) {
        Ok(decision) => decision,
        Err(response) => return *response,
    };
    pass_on(&state, state.service.decide_task(&id, &decision))
}

pub(super) async fn get_delivery(State(state): State<AppState>, Query(delivery): Query<DeliveryRef>) -> Response {
    match state.service.delivery_detail(&delivery).await {
        Ok(detail) => axum::Json(detail).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn get_delivery_file(
    State(state): State<AppState>,
    Query(query): Query<DeliveryFileQuery>,
) -> Response {
    match state.service.delivery_file(query).await {
        Ok(file) => axum::Json(file).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn get_delivery_pictures(
    State(state): State<AppState>,
    Query(query): Query<DeliveryPicturesQuery>,
) -> Response {
    match state.service.delivery_pictures(query).await {
        Ok(pictures) => axum::Json(pictures).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn resolve_conflicts(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave a launch halfway.
    let service = state.service.clone();
    match tokio::spawn(async move { service.resolve_conflicts(&delivery).await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn address_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    // Apart from the request, as a launch is.
    let service = state.service.clone();
    match tokio::spawn(async move { service.address_delivery(&delivery).await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn get_delivery_jobs(State(state): State<AppState>, Query(delivery): Query<DeliveryRef>) -> Response {
    match state.service.delivery_jobs(&delivery).await {
        Ok(jobs) => axum::Json(jobs).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn get_triage(State(state): State<AppState>, Query(delivery): Query<DeliveryRef>) -> Response {
    match state.service.triage(&delivery).await {
        Ok(triage) => axum::Json(triage).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn set_triage(State(state): State<AppState>, body: Bytes) -> Response {
    let input: TriageInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.set_triage(input).await {
        Ok(triage) => axum::Json(triage).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn get_review_threads(State(state): State<AppState>, Query(delivery): Query<DeliveryRef>) -> Response {
    match state.service.delivery_threads(&delivery).await {
        Ok(threads) => axum::Json(threads).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn answer_thread(State(state): State<AppState>, body: Bytes) -> Response {
    let input: ThreadAnswerInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave a thread answered but open.
    let service = state.service.clone();
    match tokio::spawn(async move { service.answer_thread(input).await }).await {
        Ok(Ok(threads)) => axum::Json(threads).into_response(),
        Ok(Err(error)) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn await_colleague(State(state): State<AppState>, body: Bytes) -> Response {
    let input: AwaitingInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.await_colleague(&input.delivery, input.is_awaiting))
}

/// The user does not wait for the next look at the forges.
pub(super) async fn refresh_deliveries(State(state): State<AppState>) -> Response {
    // Apart from the request: a client that hangs up must not leave a review half launched.
    let service = state.service.clone();
    match tokio::spawn(async move { service.refresh_deliveries().await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn approve_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let input: ApproveDeliveryInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave the forge and Atlas apart.
    let service = state.service.clone();
    match tokio::spawn(async move { service.approve_delivery(&input.delivery, input.is_approved).await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn discuss_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    match state.service.discuss_delivery(&delivery) {
        Ok(discussion) => axum::Json(DiscussionView {
            channel_id: discussion.id,
        })
        .into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn set_merge_options(State(state): State<AppState>, body: Bytes) -> Response {
    let input: MergeOptionsInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.set_merge_options(&input.delivery, input.options))
}

pub(super) async fn give_verdict(State(state): State<AppState>, body: Bytes) -> Response {
    let input: VerdictInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not have it posted twice.
    let service = state.service.clone();
    match tokio::spawn(async move { service.give_verdict(input).await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn fix_findings(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    done(state.service.fix_findings(&delivery))
}

pub(super) async fn review_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    done(state.service.review_delivery(&delivery))
}

pub(super) async fn open_environment(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    match state.service.open_environment(&delivery).await {
        Ok(address) => axum::Json(address).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn close_environment(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    state.service.close_environment(&delivery.agent_id);
    done(Ok(()))
}

pub(super) async fn merge_deliveries(State(state): State<AppState>, body: Bytes) -> Response {
    let input: MergeDeliveriesInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave a merge halfway.
    let service = state.service.clone();
    match tokio::spawn(async move { service.merge_deliveries(&input.deliveries).await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

pub(super) async fn write_habit(State(state): State<AppState>, body: Bytes) -> Response {
    let input: CreateHabitInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.write_habit(&input.text) {
        Ok(habit) => (StatusCode::CREATED, axum::Json(habit)).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn change_habit(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: ChangeHabitInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    if input.time.is_some() || input.days.is_some() {
        return done(
            state
                .service
                .set_point(&id, input.time.as_deref(), input.days.as_deref()),
        );
    }
    done(state.service.change_habit(&id, input.text.as_deref(), input.is_on))
}

pub(super) async fn remove_habit(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.remove_habit(&id))
}

pub(super) async fn open_channel(State(state): State<AppState>, body: Bytes) -> Response {
    let input: CreateChannelInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.open_channel(&input) {
        Ok(channel) => (StatusCode::CREATED, axum::Json(channel)).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub(super) async fn rename_channel(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: ChannelTitleInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.rename_channel(&id, &input.title))
}

pub(super) async fn archive_channel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.archive_channel(&id))
}

pub(super) async fn reopen_channel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.reopen_channel(&id))
}

/// What deleting the channel would lose, which the client shows before it asks.
pub(super) async fn get_channel_deletion(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.service.channel_deletion(&id) {
        Ok(deletion) => axum::Json(deletion).into_response(),
        Err(error) => failure(error, StatusCode::NOT_FOUND),
    }
}

pub(super) async fn delete_channel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.delete_channel(&id))
}

/// Hands on words of the user meant for the session of a thread, when there are any.
fn pass_on(state: &ServerDeps, outcome: Result<Option<ThreadMessage>>) -> Response {
    done(outcome.and_then(|message| match message {
        Some(message) => state.orchestrator.say(message).map(drop),
        None => Ok(()),
    }))
}

pub(super) async fn answer_card(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: CardAnswerInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave a launch halfway.
    let service = state.service.clone();
    let answered = tokio::spawn(async move { service.answer_card(&id, input).await }).await;
    pass_on(
        &state,
        answered.unwrap_or_else(|error| Err(Error::internal(error.to_string()))),
    )
}

#[derive(Deserialize)]
struct CorrectionInput {
    text: String,
}

pub(super) async fn correct_decision(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: CorrectionInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    pass_on(&state, state.service.correct_decision(&id, &input.text))
}

/// The user takes back what a message tells: a hand-over, an archiving, a setting.
pub(super) async fn undo_message(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.orchestrator.undo(&id))
}

pub(super) async fn start_launch(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let service = state.service.clone();
    let started = tokio::spawn(async move { service.start_launch(&id).await }).await;
    done(started.unwrap_or_else(|error| Err(Error::internal(error.to_string()))))
}

pub(super) async fn cancel_launch(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.cancel_launch(&id))
}

pub(super) async fn set_setting(State(state): State<AppState>, body: Bytes) -> Response {
    let input: SettingInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.set_setting(&input).map(drop))
}

pub(super) async fn set_onboarding(State(state): State<AppState>, body: Bytes) -> Response {
    let input: OnboardingInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.set_onboarding_step(input.step))
}

/// Posts a message in a thread and tells the clients.
fn say(state: &ServerDeps, thread: &ThreadId, role: MessageRole, kind: MessageKind, text: &str) -> Result<()> {
    let extras = MessageExtras {
        kind: Some(kind),
        channel_id: thread.clone(),
        ..MessageExtras::default()
    };
    state.service.post_message_as(role, text, None, extras).map(drop)
}

fn post_message_to_factory(state: &ServerDeps, input: PostMessageInput) -> Result<()> {
    let thread = input.channel_id;
    if let Some(id) = &thread {
        state.service.take_up_channel(id)?;
    }
    say(state, &thread, MessageRole::User, MessageKind::Text, &input.text)?;
    if input.broadcast && state.service.active_agent_count()? > 0 {
        let count = state.service.broadcast(&input.text)?;
        return say(
            state,
            &thread,
            MessageRole::Assistant,
            MessageKind::Broadcast,
            &tr!(
                "Message diffusé à {count} agent{}.",
                "Message broadcast to {count} agent{}.",
                if count > 1 { "s" } else { "" }
            ),
        );
    }
    // A broadcast nobody would receive is most often an answer to the orchestrator sent with the toggle left on.
    if input.broadcast {
        say(
            state,
            &thread,
            MessageRole::Assistant,
            MessageKind::Broadcast,
            &tr!(
                "Aucun agent actif à qui diffuser : le message part à l'orchestrateur.",
                "No active agent to broadcast to: the message goes to the orchestrator."
            ),
        )?;
    }
    tokio::spawn(
        state
            .orchestrator
            .chat(thread, input.text, input.mentions, input.projects),
    );
    Ok(())
}

pub(super) async fn post_message(State(state): State<AppState>, body: Bytes) -> Response {
    let input = match parse_body(&body, PostMessageInput::validated) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match post_message_to_factory(&state, input) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(error) => failure(error, StatusCode::NOT_FOUND),
    }
}
