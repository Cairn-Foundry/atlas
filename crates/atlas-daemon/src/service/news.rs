// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the main thread is told of a work that moved: the facts a session puts in words, and the
//! words Atlas has of its own when no session can.

use crate::contract::{MergeRequestState, MessageAction, TaskAuthor};
use crate::error::Result;
use crate::language::tr;
use crate::store::{AgentRecord, HabitEvent, MessageExtras};

use super::channels::cut_at_word;
use super::steps::first_words;
use super::{AgentService, Wakeup};

/// How much of a field of a step the session that words the news reads.
const FIELD_MAX_CHARS: usize = 900;
/// Longer, an answer is no message to read at a glance.
const NEWS_MAX_CHARS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewsEvent {
    Opened,
    FeedbackHandled,
    /// A merge request already delivered was reviewed and pushed once more.
    Updated,
    Merged,
    /// Merge requests someone else opened were read.
    Reviewed,
    /// A work that opens no merge request is over; what it leaves to read.
    Done {
        report: Option<String>,
    },
    /// An audit or an analysis is over: its board waits for what the user makes of it.
    Reported,
    /// The work is over, but for this reason the user must decide.
    Held {
        reason: String,
    },
}

/// A work moved, and the user must learn it in the main thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    pub agent_id: String,
    pub event: NewsEvent,
}

/// The name of the subject as its channel shows it, which makes it a link in the thread.
fn subject(agent: &AgentRecord) -> &str {
    let title = agent.channel.as_ref().map(|channel| channel.title.trim());
    title.filter(|title| !title.is_empty()).unwrap_or(&agent.title)
}

impl NewsEvent {
    fn fact(&self) -> String {
        match self {
            Self::Opened => "you opened the merge request; it waits for his review".to_owned(),
            Self::FeedbackHandled => {
                "you handled the feedback left on the merge request; it waits for his review again".to_owned()
            }
            Self::Updated => {
                "you reviewed the last changes of the merge request, already open, and brought it up to date; it waits for his review"
                    .to_owned()
            }
            Self::Merged => "the merge request was just merged".to_owned(),
            Self::Reviewed => {
                "you finished reviewing merge requests; the report waits for him under Deliveries (Livraison in French)"
                    .to_owned()
            }
            Self::Done { .. } => "you finished the work; it opens no merge request".to_owned(),
            Self::Reported => {
                "you finished the report he needed; it is drawn as a board in the subject, and you wait for his decision and his remarks before going on"
                    .to_owned()
            }
            Self::Held { reason } => {
                format!("you finished, but something is left that he must decide about: {reason}")
            }
        }
    }

    fn plain(&self, agent: &AgentRecord) -> String {
        let subject = subject(agent);
        match self {
            Self::Opened => {
                if agent.merge_requests.len() > 1 {
                    tr!(
                        "J'ai terminé **{subject}** : les MR vous attendent dans Livraison.",
                        "I finished **{subject}**: the MRs wait for you under Deliveries."
                    )
                } else {
                    tr!(
                        "J'ai terminé **{subject}** : la MR vous attend dans Livraison.",
                        "I finished **{subject}**: the MR waits for you under Deliveries."
                    )
                }
            }
            Self::FeedbackHandled => tr!(
                "J'ai traité les retours sur **{subject}**, vous pouvez reprendre la relecture.",
                "I handled the feedback on **{subject}**, you can go on with your review."
            ),
            Self::Updated => tr!(
                "J'ai mis à jour **{subject}** et relu mes changements : la MR vous attend dans Livraison.",
                "I brought **{subject}** up to date and reviewed my changes: the MR waits for you under Deliveries."
            ),
            Self::Merged => tr!("**{subject}** vient d'être mergé.", "**{subject}** was just merged."),
            Self::Reviewed => tr!(
                "J'ai relu **{subject}** : mon rapport est dans Livraison.",
                "I reviewed **{subject}**: my report is under Deliveries."
            ),
            Self::Done { report } => {
                let done = tr!("J'ai terminé **{subject}**.", "I finished **{subject}**.");
                match report {
                    Some(report) => format!("{done} {}", first_words(report)),
                    None => done,
                }
            }
            Self::Reported => tr!(
                "Mon rapport sur **{subject}** est prêt : j'attends vos retours pour la suite.",
                "My report on **{subject}** is ready: I wait for your remarks before going on."
            ),
            Self::Held { reason } => tr!(
                "J'ai terminé **{subject}**, mais il me faut votre décision : {reason}.",
                "I finished **{subject}**, but I need your decision: {reason}."
            ),
        }
    }
}

impl AgentService {
    /// Tells the main thread that a work moved, in the words of a session when one can write them:
    /// the user need not open the channels one by one to learn what is over.
    pub(super) fn announce(&self, agent: &AgentRecord, event: NewsEvent) -> Result<()> {
        let title = &agent.title;
        match event {
            NewsEvent::Opened => {
                self.note_event(agent, HabitEvent::Opened, &format!("merge request opened: {title}"))?;
            }
            NewsEvent::Reviewed | NewsEvent::Done { .. } | NewsEvent::Reported => {
                self.note_event(agent, HabitEvent::Finished, &format!("work handed over: {title}"))?;
            }
            _ => {}
        }
        let news = News {
            agent_id: agent.id.clone(),
            event,
        };
        if self.has_quota()? && self.send_wakeup(Wakeup::News(news.clone())) {
            return Ok(());
        }
        self.tell_news(&news, None).map(drop)
    }

    /// Posts the news in the main thread, with a way to its channel: in `words` when they hold,
    /// else in those of Atlas. That of a work nobody asked for now waits for the next message about
    /// the tasks. Returns the words of the news.
    pub fn tell_news(&self, news: &News, words: Option<&str>) -> Result<String> {
        let agent = self.store().require_agent(&news.agent_id)?;
        let words = words
            .map(str::trim)
            .filter(|words| words.chars().count() > 1 && words.chars().count() <= NEWS_MAX_CHARS);
        let text = match words {
            Some(words) => words.to_owned(),
            None => {
                let mut text = news.event.plain(&agent);
                let found = self.tasks_found_by(&agent)?;
                if !found.is_empty() && news.event != NewsEvent::Merged {
                    let found = found.join(", ");
                    text.push_str(&tr!(
                        "\nEn chemin, j'ai aussi noté dans vos tâches : {found}.",
                        "\nOn the way, I also wrote down in your tasks: {found}."
                    ));
                }
                text
            }
        };
        // What stops for a decision is told at once.
        if !matches!(news.event, NewsEvent::Held { .. }) && self.keep_news(&agent, &text)? {
            return Ok(text);
        }
        let actions = agent.channel.iter().map(|channel| MessageAction::Channel {
            channel_id: channel.id.clone(),
        });
        let extras = MessageExtras {
            actions: actions.collect(),
            ..MessageExtras::default()
        };
        self.post_message(&text, None, extras)?;
        Ok(text)
    }

    /// The titles of the open tasks the agent reported while it worked.
    fn tasks_found_by(&self, agent: &AgentRecord) -> Result<Vec<String>> {
        let is_its_own = |label: Option<&String>| label == Some(&agent.ticket_ref);
        Ok(self
            .store()
            .open_tasks()?
            .into_iter()
            .filter(|task| task.created_at >= agent.created_at)
            .filter(|task| {
                let mut origins = task.content.origins.iter();
                origins.any(|origin| origin.author == TaskAuthor::Agent && is_its_own(origin.label.as_ref()))
            })
            .map(|task| task.content.title)
            .collect())
    }

    /// All the session that words the news knows of it.
    pub fn describe_news(&self, news: &News) -> Result<String> {
        let agent = self.store().require_agent(&news.agent_id)?;
        let mut lines = vec![
            format!("What just happened: {}.", news.event.fact()),
            format!("Subject, its exact title: {}", subject(&agent)),
            format!("Project: {}", agent.repo_name),
        ];
        lines.extend(
            agent
                .note
                .as_ref()
                .map(|note| format!("What he asked: {}", short(note))),
        );
        lines.extend(agent.merge_requests.iter().map(|request| {
            let title = request.title.as_deref().unwrap_or("no title read yet");
            let state = match request.state {
                Some(MergeRequestState::Merged) => "merged",
                Some(MergeRequestState::Closed) => "closed",
                _ => "open",
            };
            format!("Merge request: {title} ({state})")
        }));
        let outputs = agent
            .steps
            .iter()
            .filter_map(|step| Some((&step.name, step.output.as_ref()?)));
        for (step, output) in outputs {
            let fields = output.iter().filter(|(_, text)| !text.trim().is_empty());
            lines.extend(fields.map(|(field, text)| format!("Handed over by {step}, {field}: {}", short(text))));
        }
        if let Some(channel) = &agent.channel {
            let decisions = self.store().list_decisions(&channel.id)?;
            lines.extend(
                decisions
                    .iter()
                    .filter(|decision| decision.correction.is_none())
                    .map(|decision| {
                        let reason = decision.reason.as_deref().unwrap_or("none given");
                        format!(
                            "Decided for him: {}: {}. Reason: {reason}",
                            decision.subject, decision.choice
                        )
                    }),
            );
            let launches = self.launches_of(&channel.id)?;
            lines.extend(launches.iter().map(|launch| {
                let waits = launch
                    .conditions
                    .iter()
                    .map(|condition| self.describe_condition(condition));
                format!(
                    "Starts by itself next: {} ({})",
                    launch.title,
                    waits.collect::<Vec<_>>().join(", ")
                )
            }));
        }
        let found = self.tasks_found_by(&agent)?;
        lines.extend(
            found
                .iter()
                .map(|title| format!("Problem you noticed and wrote down as a task: {title}")),
        );
        let said = self.thread(None, None, None)?.messages;
        let last = said
            .iter()
            .rev()
            .filter(|message| !message.text.is_empty())
            .take(2)
            .map(|message| format!("Already said in the conversation: {}", short(&message.text)));
        lines.extend(last);
        Ok(lines.join("\n"))
    }
}

fn short(text: &str) -> String {
    cut_at_word(text, FIELD_MAX_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::tasks::TaskInput;
    use crate::testing::Env;

    #[tokio::test]
    async fn words_hold_only_when_they_read_at_a_glance() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let news = News {
            agent_id: agent.id.clone(),
            event: NewsEvent::Merged,
        };
        let tell = |words: &str| env.service.tell_news(&news, Some(words)).expect("news");
        assert_eq!(tell(" C'est parti en production. "), "C'est parti en production.");
        let plain = news.event.plain(&agent);
        for unusable in ["", "-", &"trop long ".repeat(200)] {
            assert_eq!(tell(unusable), plain);
        }
    }

    #[tokio::test]
    async fn only_the_problems_the_agent_noticed_itself_are_told() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.write_task("Une idée de l'utilisateur").expect("task");
        let found = TaskInput {
            title: Some("Accents perdus dans les devis".to_owned()),
            ..TaskInput::default()
        };
        env.service.propose_task(&agent.id, found).expect("task");
        let news = News {
            agent_id: agent.id.clone(),
            event: NewsEvent::Opened,
        };
        let facts = env.service.describe_news(&news).expect("facts");
        assert!(
            facts.contains("wrote down as a task: Accents perdus dans les devis"),
            "{facts}"
        );
        assert!(!facts.contains("Une idée de l'utilisateur"), "{facts}");
        let told = env.service.tell_news(&news, None).expect("news");
        assert!(
            told.ends_with("j'ai aussi noté dans vos tâches : Accents perdus dans les devis."),
            "{told}"
        );
    }
}
