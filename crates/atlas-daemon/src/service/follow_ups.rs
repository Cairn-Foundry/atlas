// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Atlas promised to follow, such as a deployment under way: looked at now and then until it
//! ends, so that "I tell you as soon as it is done" is kept.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::clock::{iso, parse_iso};
use crate::contract::{MessageAction, MessageRole};
use crate::error::{Result, refuse};
use crate::store::MessageExtras;

use super::AgentService;

const FOLLOW_UPS_KEY: &str = "follow-ups";
/// Each look is a session: only a few things are followed at once, and never by the minute.
const FOLLOW_UP_LIMIT: usize = 5;
const EVERY_MINUTES: std::ops::RangeInclusive<i64> = 3..=240;
const MOST_HOURS: i64 = 48;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUp {
    pub id: String,
    /// What is followed, in the words the master reads.
    pub about: String,
    /// How to know where it stands.
    pub check: String,
    /// Where it was promised, none for the main thread.
    channel_id: Option<String>,
    every_minutes: i64,
    next_at: String,
    until: String,
}

impl FollowUp {
    /// Whether nobody looks again after `now`.
    pub fn is_last_look(&self, now: DateTime<Utc>) -> bool {
        parse_iso(&self.until).is_none_or(|until| until <= now)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowUpInput {
    about: String,
    check: String,
    every_minutes: i64,
    for_hours: i64,
}

impl AgentService {
    fn follow_ups(&self) -> Result<Vec<FollowUp>> {
        let kept = self.store().get_value(FOLLOW_UPS_KEY)?.unwrap_or_default();
        Ok(serde_json::from_str(&kept).unwrap_or_default())
    }

    fn keep_follow_ups(&self, follow_ups: &[FollowUp]) -> Result<()> {
        self.store()
            .set_value(FOLLOW_UPS_KEY, &serde_json::json!(follow_ups).to_string())
    }

    pub fn add_follow_up(&self, input: FollowUpInput, channel_id: Option<&str>) -> Result<String> {
        let (about, check) = (input.about.trim(), input.check.trim());
        if about.is_empty() || check.is_empty() {
            refuse!("about et check : texte vide", "about and check: empty text");
        }
        let mut follow_ups = self.follow_ups()?;
        if follow_ups.len() >= FOLLOW_UP_LIMIT {
            let known: Vec<_> = follow_ups
                .iter()
                .map(|known| format!("{} ({})", known.about, known.id))
                .collect();
            refuse!(
                "déjà {FOLLOW_UP_LIMIT} suivis en cours : {}",
                "already {FOLLOW_UP_LIMIT} follow-ups under way: {}",
                known.join(", ")
            );
        }
        let every_minutes = input.every_minutes.clamp(*EVERY_MINUTES.start(), *EVERY_MINUTES.end());
        let id = uuid::Uuid::new_v4().to_string();
        follow_ups.push(FollowUp {
            id: id.clone(),
            about: about.to_owned(),
            check: check.to_owned(),
            channel_id: channel_id.map(str::to_owned),
            every_minutes,
            next_at: iso(self.now() + Duration::minutes(every_minutes)),
            until: iso(self.now() + Duration::hours(input.for_hours.clamp(1, MOST_HOURS))),
        });
        self.keep_follow_ups(&follow_ups)?;
        Ok(format!(
            "Followed every {every_minutes} minutes, id {id}. Atlas tells the master by itself once it ends: tell him you will, and do not wait for it."
        ))
    }

    /// Gives up what was followed. Returns whether it still was.
    pub fn end_follow_up(&self, id: &str) -> Result<bool> {
        let mut follow_ups = self.follow_ups()?;
        let count = follow_ups.len();
        follow_ups.retain(|follow_up| follow_up.id != id);
        let was_followed = follow_ups.len() < count;
        if was_followed {
            self.keep_follow_ups(&follow_ups)?;
        }
        Ok(was_followed)
    }

    /// What it is time to look at. One that reached its end is looked at once more, then forgotten.
    pub fn take_due_follow_ups(&self) -> Result<Vec<FollowUp>> {
        let mut follow_ups = self.follow_ups()?;
        if follow_ups.is_empty() || !self.has_quota()? {
            return Ok(Vec::new());
        }
        let now = self.now();
        let mut due = Vec::new();
        let mut kept = Vec::new();
        for mut follow_up in follow_ups.drain(..) {
            // Put away with its channel: nobody waits for it any more.
            if let Some(id) = &follow_up.channel_id
                && self
                    .store()
                    .get_channel(id)?
                    .is_none_or(|channel| channel.archived_at.is_some())
            {
                continue;
            }
            if parse_iso(&follow_up.next_at).is_some_and(|next_at| next_at > now) {
                kept.push(follow_up);
                continue;
            }
            due.push(follow_up.clone());
            if !follow_up.is_last_look(now) {
                follow_up.next_at = iso(now + Duration::minutes(follow_up.every_minutes));
                kept.push(follow_up);
            }
        }
        self.keep_follow_ups(&kept)?;
        Ok(due)
    }

    /// Tells the master how it ended, where it was promised and in the main thread.
    pub fn tell_follow_up(&self, follow_up: &FollowUp, words: &str) -> Result<()> {
        let channel = match &follow_up.channel_id {
            Some(id) => self.store().get_channel(id)?,
            None => None,
        };
        if let Some(channel) = channel {
            let extras = MessageExtras {
                channel_id: Some(channel.id.clone()),
                ..MessageExtras::default()
            };
            self.post_message_as(MessageRole::Assistant, words, None, extras)?;
            let extras = MessageExtras {
                actions: vec![MessageAction::Channel { channel_id: channel.id }],
                ..MessageExtras::default()
            };
            let words = format!("**{}**\n\n{words}", channel.title);
            self.post_message_as(MessageRole::Assistant, &words, None, extras)?;
        } else {
            self.post_message_as(MessageRole::Assistant, words, None, MessageExtras::default())?;
        }
        self.notify(words.lines().next().unwrap_or(&follow_up.about))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Env, refusal};

    fn input(every_minutes: i64, for_hours: i64) -> FollowUpInput {
        FollowUpInput {
            about: "le déploiement de la boutique".to_owned(),
            check: "curl https://example.com/version".to_owned(),
            every_minutes,
            for_hours,
        }
    }

    #[tokio::test]
    async fn looks_again_until_it_ends_then_once_more_and_forgets_it() {
        let env = Env::new();
        env.service.add_follow_up(input(30, 1), None).expect("followed");
        assert!(env.service.take_due_follow_ups().expect("early").is_empty());
        env.clock.advance_minutes(31);
        let due = env.service.take_due_follow_ups().expect("due");
        assert!(!due[0].is_last_look(env.service.now()));
        assert!(env.service.take_due_follow_ups().expect("looked").is_empty());
        env.clock.advance_minutes(31);
        let last = env.service.take_due_follow_ups().expect("last");
        assert!(last[0].is_last_look(env.service.now()));
        env.clock.advance_minutes(300);
        assert!(env.service.take_due_follow_ups().expect("over").is_empty());
    }

    #[tokio::test]
    async fn never_looks_by_the_minute_nor_at_too_many_things() {
        let env = Env::new();
        for _ in 0..FOLLOW_UP_LIMIT {
            env.service.add_follow_up(input(0, 500), None).expect("followed");
        }
        env.clock.advance_minutes(2);
        assert!(env.service.take_due_follow_ups().expect("too early").is_empty());
        assert!(refusal(env.service.add_follow_up(input(5, 1), None)).contains("boutique"));
    }

    #[tokio::test]
    async fn leaves_what_was_followed_in_a_channel_put_away() {
        let env = Env::new();
        let channel = env
            .service
            .create_channel("Boutique", true, None, None)
            .expect("channel");
        env.service
            .add_follow_up(input(5, 1), Some(&channel.id))
            .expect("followed");
        env.service.archive_channel(&channel.id).expect("archived");
        env.clock.advance_minutes(10);
        assert!(env.service.take_due_follow_ups().expect("none").is_empty());
    }
}
