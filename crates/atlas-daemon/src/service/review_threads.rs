// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What people say of a delivery on its forge: the threads the user reads and answers in Atlas, the
//! approval he gives there, and the colleague he waits for.

use crate::clock::iso;
use crate::contract::{AwaitingState, DeliveryRef, ReviewThreadView, ThreadAnswerInput};
use crate::error::{Result, refuse};
use crate::forge::ForgeReading;
use crate::store::{DeliveryContent, MergeRequestRecord};

use super::{AgentService, Event};

/// Where the merge request stands with the colleague it was left to.
pub(super) fn awaiting_of(merge_request: &MergeRequestRecord, content: &DeliveryContent) -> Option<AwaitingState> {
    let since = content.awaiting_since.as_ref()?;
    let did = merge_request.reviews.colleague_at.as_ref();
    Some(if did.is_some_and(|at| at > since) {
        AwaitingState::Answered
    } else {
        AwaitingState::Waiting
    })
}

impl AgentService {
    /// The threads still open, asked of the forge at each call.
    pub async fn delivery_threads(&self, delivery: &DeliveryRef) -> Result<Vec<ReviewThreadView>> {
        let (_, _, reference) = self.require_delivery(delivery)?;
        match self.0.deps.forge.threads(reference).await {
            Ok(threads) => Ok(threads),
            Err(error) => refuse!("commentaires illisibles : {error}", "unreadable comments: {error}"),
        }
    }

    /// The user answers a thread, resolves it, or both. Answers the threads still open.
    pub async fn answer_thread(&self, input: ThreadAnswerInput) -> Result<Vec<ReviewThreadView>> {
        let (agent, merge_request, reference) = self.require_delivery(&input.delivery)?;
        let text = input.text.trim();
        if text.is_empty() && !input.is_resolved {
            refuse!("la réponse est vide", "the answer is empty");
        }
        let forge = &self.0.deps.forge;
        if !text.is_empty() {
            let posted = forge.reply(reference.clone(), input.thread_id.clone(), text.to_owned());
            if let Err(error) = posted.await {
                refuse!("réponse non publiée : {error}", "answer not posted: {error}");
            }
        }
        if input.is_resolved
            && let Err(error) = forge.resolve_thread(reference, input.thread_id).await
        {
            refuse!("commentaire non résolu : {error}", "comment not resolved: {error}");
        }
        // What waits for an answer is no longer the same.
        self.read_merge_request(&agent, &merge_request).await?;
        self.delivery_threads(&input.delivery).await
    }

    /// The user leaves a delivery to a colleague, or takes it back.
    pub fn await_colleague(&self, delivery: &DeliveryRef, is_awaiting: bool) -> Result<()> {
        let (_, merge_request, _) = self.require_delivery(delivery)?;
        let content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        if is_awaiting && content.assignment.is_some() {
            refuse!(
                "cette MR vous est attribuée : c'est votre retour qui est attendu",
                "this MR is assigned to you: your answer is the one waited for"
            );
        }
        // From what was last read of the forge, not from now: what came since was not seen by the user.
        let seen = merge_request.reviews.colleague_at.unwrap_or_else(|| iso(self.now()));
        let content = DeliveryContent {
            awaiting_since: is_awaiting.then_some(seen),
            ..content
        };
        self.store()
            .save_delivery(&delivery.agent_id, &delivery.url, &content)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// The approval of the user is the one its forge holds, wherever he gave it or took it back.
    pub(super) fn follow_forge_approval(&self, agent_id: &str, url: &str, reading: &ForgeReading) -> Result<()> {
        let known = self.store().delivery(agent_id, url)?;
        let head = Some(reading.head_sha.clone());
        let mut content = known.clone();
        match reading.reviews.own_approval() {
            Some(approval) if approval.is_on_head => {
                content.approved_sha.clone_from(&head);
                content.forge_approved_sha = head;
                content.is_approved_by_atlas = false;
            }
            Some(_) => {}
            None => {
                let withdrawn = content.forge_approved_sha.take();
                if withdrawn.is_some() && withdrawn == content.approved_sha {
                    content.approved_sha = None;
                }
            }
        }
        if content != known {
            self.store().save_delivery(agent_id, url, &content)?;
            self.emit(Event::Deliveries);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{DeliveryApproval, DeliveryView};
    use crate::forge::Reviews;
    use crate::service::deliveries::tests::{delivered, small};
    use crate::testing::{Env, MR, approver, reading, refusal};

    fn view(env: &Env) -> DeliveryView {
        env.service.delivery_views().expect("views").remove(0)
    }

    async fn read_again(env: &Env, reviews: Reviews) {
        env.forge.set(MR, Ok(ForgeReading { reviews, ..reading() }));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
    }

    #[tokio::test]
    async fn leaves_a_delivery_to_a_colleague_until_one_does_something_on_it() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        let did = |at: &str| Reviews {
            colleague_at: Some(at.to_owned()),
            ..Reviews::default()
        };
        read_again(&env, did("2026-01-01T10:00:00.000Z")).await;
        env.service.await_colleague(&delivery, true).expect("wait");
        let shown = view(&env);
        assert_eq!(shown.awaiting, Some(AwaitingState::Waiting));
        assert!(shown.blocker.is_some(), "it asks nothing of the user");
        read_again(&env, did("2026-01-01T10:00:00.000Z")).await;
        assert_eq!(view(&env).awaiting, Some(AwaitingState::Waiting));
        read_again(&env, did("2026-01-01T10:00:01.000Z")).await;
        let shown = view(&env);
        assert_eq!((shown.awaiting, shown.blocker), (Some(AwaitingState::Answered), None));
        env.service.await_colleague(&delivery, false).expect("back");
        assert_eq!(view(&env).awaiting, None);
    }

    #[tokio::test]
    async fn follows_the_approval_the_user_gives_or_takes_back_on_the_forge() {
        let env = Env::new();
        delivered(&env, small()).await;
        let approved = Reviews {
            approvers: vec![approver("sam", false), approver("jane", true)],
            ..Reviews::default()
        };
        read_again(&env, approved.clone()).await;
        let shown = view(&env);
        assert_eq!(shown.approvers, approved.approvers);
        assert_eq!(
            (shown.approval, shown.is_approved_on_forge),
            (Some(DeliveryApproval::User), true)
        );
        read_again(&env, Reviews::default()).await;
        let shown = view(&env);
        assert!(shown.approval != Some(DeliveryApproval::User) && !shown.is_approved_on_forge);
    }

    #[tokio::test]
    async fn answers_and_resolves_a_thread_in_the_name_of_the_user() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        let thread = |id: &str| ReviewThreadView {
            id: id.to_owned(),
            url: format!("{MR}#note_{id}"),
            path: None,
            line: None,
            comments: Vec::new(),
        };
        env.forge.set_threads(vec![thread("1"), thread("2")]);
        let answer = |text: &str, is_resolved| ThreadAnswerInput {
            delivery: delivery.clone(),
            thread_id: "1".to_owned(),
            text: text.to_owned(),
            is_resolved,
        };
        assert!(refusal(env.service.answer_thread(answer(" ", false)).await).contains("vide"));
        let open = env.service.answer_thread(answer("Oui", false)).await.expect("reply");
        assert_eq!(open.len(), 2);
        assert_eq!(env.forge.replies()[0].1, "Oui");
        let open = env.service.answer_thread(answer("", true)).await.expect("resolve");
        assert_eq!(open, [thread("2")]);
        assert_eq!(env.forge.replies().len(), 1);
    }
}
