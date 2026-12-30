// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The work of the orchestrator nobody waits for: the tasks and the habits it reads apart from the
//! conversations, one at a time.

use std::future::Future;

use super::{NOTHING_TO_ADD, Orchestrator, RunScope};
use crate::contract::{HabitState, MessageRole};
use crate::error::{Error, Result};
use crate::language::tr;
use crate::service::{Errand, News};
use crate::store::{OrchestratorRunKind, TaskRecord};

impl Orchestrator {
    /// Work nobody waits for: a one-shot run, after the ones sent before it.
    pub fn handle_errand(&self, errand: Errand) -> impl Future<Output = ()> + Send + 'static {
        let orchestrator = self.clone();
        async move {
            let _turn = orchestrator.0.errand.lock().await;
            let outcome = orchestrator.run_errand(&errand).await;
            orchestrator.report(&None, outcome);
            if let Errand::Comment { task_id } = &errand {
                orchestrator.report(&None, orchestrator.0.service.end_answer(task_id));
            }
        }
    }

    /// A habit the master just wrote, read apart from the conversations as an errand is.
    pub fn handle_new_habit(&self, habit_id: String) -> impl Future<Output = ()> + Send + 'static {
        let orchestrator = self.clone();
        async move {
            let _turn = orchestrator.0.errand.lock().await;
            let outcome = orchestrator.read_habit(&habit_id).await;
            orchestrator.report(&None, outcome);
        }
    }

    /// A work moved: its news is put in words, and told in those of Atlas when that fails.
    pub fn handle_news(&self, news: News) -> impl Future<Output = ()> + Send + 'static {
        let orchestrator = self.clone();
        async move {
            let service = &orchestrator.0.service;
            let words = match service.describe_news(&news) {
                Ok(facts) => orchestrator.background_answer(facts, RunScope::News).await,
                Err(error) => Err(error),
            };
            if let Err(error) = &words {
                tracing::warn!("{}", tr!("nouvelle non rédigée : {error}", "news not worded: {error}"));
            }
            let outcome = service
                .tell_news(&news, words.ok().as_deref())
                .map(|text| orchestrator.told().push(text));
            orchestrator.report(&None, outcome);
        }
    }

    async fn run_errand(&self, errand: &Errand) -> Result<()> {
        let task_id = errand.task_id();
        // Decided, merged or given up while the errand waited its turn.
        let Some(task) = self.0.store.get_task(task_id)? else {
            return Ok(());
        };
        if !task.state.is_open() && !matches!(errand, Errand::Comment { .. }) {
            return Ok(());
        }
        if matches!(errand, Errand::Digest { .. }) {
            // Asked for again at the next reading of the tickets: the master has the text meanwhile.
            if let Err(error) = self.digest(task).await {
                tracing::warn!(
                    "{}",
                    tr!("ticket non résumé : {error}", "ticket without a digest: {error}")
                );
            }
            return Ok(());
        }
        let prompt = self.describe_errand(errand, task)?;
        let answer = self
            .errand_answer(prompt, matches!(errand, Errand::Explore { .. }))
            .await?;
        let answer = answer.trim();
        if matches!(errand, Errand::Comment { .. }) && !answer.is_empty() && answer != NOTHING_TO_ADD {
            self.0.service.add_comment(task_id, MessageRole::Assistant, answer)?;
        }
        Ok(())
    }

    async fn digest(&self, task: TaskRecord) -> Result<()> {
        if !task.content.is_raw {
            return Ok(());
        }
        let prompt = format!("The ticket:\n\n{}\n\n{}", task.content.title, task.content.summary);
        let answer = self.background_answer(prompt, RunScope::Digest).await?;
        self.0.service.keep_digest(&task.id, &answer)
    }

    /// Draws the name and the summary of a channel from its first words, while its session already
    /// answers them. A failure is not told: the words themselves then make the name.
    pub fn name_channel(&self, channel_id: String, words: String) -> impl Future<Output = ()> + Send + 'static {
        let orchestrator = self.clone();
        async move {
            let service = &orchestrator.0.service;
            if !service.start_naming(&channel_id).unwrap_or(false) {
                return;
            }
            let answer = orchestrator
                .background_answer(format!("The first message:\n\n{words}"), RunScope::Naming)
                .await;
            if let Err(error) = &answer {
                tracing::warn!(
                    "{}",
                    tr!("channel sans nom : {error}", "channel without a name: {error}")
                );
            }
            let named = service.end_naming(&channel_id, &words, answer.ok().as_deref());
            orchestrator.report(&Some(channel_id), named);
        }
    }

    async fn errand_answer(&self, prompt: String, is_deep: bool) -> Result<String> {
        self.background_answer(prompt, RunScope::Errand { is_deep }).await
    }

    async fn background_answer(&self, prompt: String, scope: RunScope) -> Result<String> {
        let result = self.run(prompt, None, scope.clone()).await?;
        self.record(OrchestratorRunKind::Errand, &scope, &result)?;
        if result.is_error {
            let reason = if result.text.is_empty() {
                tr!("échec d'un travail de fond", "a background errand failed")
            } else {
                result.text
            };
            return Err(Error::Internal(reason));
        }
        Ok(result.text)
    }

    /// Has a session work out when a habit applies. One it says nothing of goes back to the master.
    async fn read_habit(&self, habit_id: &str) -> Result<()> {
        // Removed, or read by the main session, while the errand waited its turn.
        let Some(habit) = self
            .0
            .store
            .get_habit(habit_id)?
            .filter(|habit| habit.content.state == HabitState::Reading)
        else {
            return Ok(());
        };
        let prompt = [
            "Errand: the master wrote this habit, something you will do by yourself when its moment comes. Work out what it means with save_habit and its habitId:",
            "- moments: when to wake you. An hour he does not give: 09:00. Something Atlas does not watch itself (a ticket, a review that waits, an alert) but that you could check with your tools: the hours or the interval at which to check it, and what must hold in condition.",
            "- action: what you will do then, in a few words. condition, exception: only when his words hold one. project: only when he names one.",
            "- problem, instead of moments: only when his words do not let you choose, or when no tool of yours could know it. One sentence that says what is missing.",
            "Write them in the language of the master. Do nothing of the habit itself now. Answer \"-\".",
            &format!("\nNow: {}.\nhabitId: {habit_id}\nHis words:\n{}", self.today(), habit.content.text),
        ]
        .join("\n");
        let outcome = self.errand_answer(prompt, false).await;
        self.0.service.close_habit_reading(habit_id)?;
        outcome.map(drop)
    }

    fn describe_errand(&self, errand: &Errand, task: TaskRecord) -> Result<String> {
        let (id, folder) = (task.id.clone(), task.repo_path.clone());
        let task = serde_json::to_string(&self.0.store.task_view(task.without_raw_text())?)?;
        let today = self.today();
        let errand = match errand {
            Errand::Digest { .. } => return Err(Error::internal("a digest has a prompt of its own")),
            Errand::Sort { .. } => [
                "Errand: a task just came in. Clear it up with save_task and its taskId, without changing what it asks for:",
                "- title: a few words that say what to do. summary: one or two sentences. project: when it is clear which one it is, among those of list_repos.",
                "- priority, and priorityReason in one sentence. isSmall: true only when it is quick, asks no question, touches neither data, authentication, payment nor an interface used elsewhere, and is easy to take back.",
                "- isApart: true only for a large subject that has nothing to do with the work it was found in. Left out, it is done in the channel it comes from.",
                "- reason: why it can wait. after: only when it names or implies a date or something to wait for; otherwise leave it out, it comes back at the next regular point.",
                "- list_tasks: another open task asks for the same thing: merge_tasks, the older one stays.",
                "Do not look into the code. Answer \"-\".",
            ]
            .join("\n"),
            Errand::Comment { .. } => [
                "Errand: the master wrote the last comment of this task. Answer him: your answer is posted under the task.",
                "He asks for a change: make it with save_task. He asks for something you must look up: read what it takes. A detail is missing: ask for it, in one question.",
                "He asks to start it, to put it off or to give it up: decide_task.",
            ]
            .join("\n"),
            Errand::Explore { .. } => [
                &format!(
                    "Errand: look into this task before the master decides about it. The code is in {}: read, search, reproduce, compare, as far as it takes. Change nothing, there or anywhere.",
                    folder.as_deref().unwrap_or("no folder")
                ),
                "Then save_task with its taskId and what you found, for a reader in a hurry, honest and complete:",
                "- summary: what it is really about, in one or two sentences.",
                "- sections, each with a short name in the language of the master: what you propose, why do it, why not do it, what you are not sure of. Facts you checked, with the files, not guesses. A part with nothing to say is left out.",
                "- isSmall, priority and priorityReason, when what you read changes them.",
                "The task turns out to be already done or pointless: say so in summary. Answer \"-\".",
            ]
            .join("\n"),
        };
        Ok(format!("{errand}\n\nNow: {today}.\ntaskId: {id}\nThe task:\n{task}"))
    }
}
