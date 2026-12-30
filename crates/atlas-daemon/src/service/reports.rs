// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The report of an audit or of an analysis, shown as a board that waits for what the master makes
//! of it.

use serde::Deserialize;

use crate::contract::{
    CardContent, CardKind, CardOption, CardState, ReportBoard, ReportFigure, ReportLevel, ReportTopic,
};
use crate::error::Result;
use crate::language::tr;
use crate::report::says_nothing;
use crate::store::{AgentRecord, NewCard};

use super::AgentService;
use super::steps::first_words;

/// Past these, a board is no longer read at a glance: the whole report holds the rest.
const FIGURE_LIMIT: usize = 4;
const TOPIC_LIMIT: usize = 8;

/// What an agent hands over to show its report.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShowReportInput {
    title: String,
    conclusion: String,
    level: ReportLevel,
    #[serde(default)]
    figures: Vec<ReportFigure>,
    topics: Vec<ReportTopic>,
    advice: Option<String>,
    #[serde(default)]
    options: Vec<CardOption>,
}

/// The board as it is shown: without its empty parts, nor more than a glance takes.
pub fn tidy_board(mut board: ReportBoard) -> ReportBoard {
    board
        .figures
        .retain(|figure| !figure.value.trim().is_empty() && !figure.label.trim().is_empty());
    board.figures.truncate(FIGURE_LIMIT);
    board.topics.retain(|topic| !topic.title.trim().is_empty());
    board.topics.truncate(TOPIC_LIMIT);
    for topic in &mut board.topics {
        topic.action = topic.action.take().filter(|action| !says_nothing(action));
    }
    board
}

/// The title and the text of each section of a report, its introduction first, without a title.
fn sections(text: &str) -> Vec<(&str, String)> {
    let mut sections = vec![("", String::new())];
    let mut is_code = false;
    for line in text.lines() {
        is_code ^= line.trim_start().starts_with("```");
        let title = line.trim_start_matches('#');
        if !is_code && title.len() < line.len() && title.starts_with(' ') {
            sections.push((title.trim(), String::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    sections.retain(|(_, body)| !body.trim().is_empty());
    sections
}

/// A report no agent drew a board of: its conclusion, then one topic for each of its sections.
fn card_of_text(agent: &AgentRecord, text: &str) -> CardContent {
    let mut sections = sections(text).into_iter();
    let conclusion = sections.next().map(|(_, body)| first_words(&body));
    let topics = sections.map(|(title, body)| ReportTopic {
        title: title.trim_matches('*').to_owned(),
        text: first_words(&body),
        ..ReportTopic::default()
    });
    CardContent {
        title: agent.title.clone(),
        body: conclusion,
        board: Some(tidy_board(ReportBoard {
            topics: topics.collect(),
            ..ReportBoard::default()
        })),
        ..CardContent::default()
    }
}

impl AgentService {
    fn post_report(&self, agent: &AgentRecord, content: CardContent) -> Result<()> {
        if self.store().open_card_of(&agent.id, CardKind::Report)?.is_some() {
            return self.agent_card(agent, CardKind::Report, content).map(drop);
        }
        let card = NewCard {
            channel_id: agent.channel.as_ref().map(|channel| channel.id.clone()),
            agent_id: Some(agent.id.clone()),
            kind: CardKind::Report,
            content,
        };
        self.post_card_message(card, "").map(drop)
    }

    /// An agent shows the master the board of its report.
    pub fn show_report(&self, agent_id: &str, input: ShowReportInput) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let content = CardContent {
            title: input.title,
            body: Some(input.conclusion),
            options: input.options,
            advice: input.advice.filter(|advice| !says_nothing(advice)),
            board: Some(tidy_board(ReportBoard {
                level: input.level,
                figures: input.figures,
                topics: input.topics,
                text: None,
            })),
            ..CardContent::default()
        };
        self.post_report(&agent, content)?;
        Ok("The master sees the board in the channel and decides what comes next there. Close your step: do not wait for his answer.".to_owned())
    }

    /// The agent is done: puts its whole report behind its board, drawn from the text when it drew
    /// none. Returns whether there is a report to show.
    pub(super) fn close_report(&self, agent: &AgentRecord) -> Result<bool> {
        let mut finished = agent.steps.iter().rev().filter_map(|step| step.output.as_ref());
        let text = finished
            .find_map(|output| output.get("report"))
            .filter(|text| !says_nothing(text));
        let shown = self.store().open_card_of(&agent.id, CardKind::Report)?;
        let Some(mut content) = shown
            .map(|card| card.content)
            .or_else(|| text.map(|text| card_of_text(agent, text)))
        else {
            return Ok(false);
        };
        if let Some(board) = &mut content.board {
            board.text = text.cloned();
        }
        content.suggestions = vec![
            tr!("Que ferais-tu en premier ?", "What would you do first?"),
            tr!("Note les suites en tâches", "Write the follow-ups down as tasks"),
        ];
        self.post_report(agent, content)?;
        Ok(true)
    }

    /// The master wrote in the channel: its reports have his answer.
    pub(super) fn settle_reports(&self, channel_id: &str) -> Result<()> {
        for card in self.store().open_cards()? {
            if card.kind == CardKind::Report && card.channel_id.as_deref() == Some(channel_id) {
                let card = self.store().set_card_state(&card.id, CardState::Answered, None)?;
                self.emit_card(&card)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::contract::{CardAnswerInput, CardView, ChannelState};
    use crate::testing::Env;

    const REPORT: &str = "Trois requêtes sont\nlentes.\n\n## Recherche\n\nAucun index sur le nom.\n\n```sh\n# un \
                          commentaire\n```\n\n### **Export**\n\n- lit tout";

    async fn reported(env: &Env, board: Option<serde_json::Value>) -> CardView {
        let agent = env.launch_with(&["tache", "rapport"]).await;
        env.close_step(&agent.id).await;
        if let Some(board) = board {
            let input = serde_json::from_value(board).expect("board");
            env.service.show_report(&agent.id, input).expect("shown");
        }
        env.service
            .complete_step(&agent.id, env.fields_for("rapport", &[("report", REPORT)]))
            .await
            .expect("report");
        let cards = env.service.store().open_cards().expect("cards");
        assert_eq!(cards.len(), 1);
        cards.into_iter().next().expect("card")
    }

    fn state(env: &Env) -> (ChannelState, u32) {
        let channel = env.service.channel_views(false).expect("channels").remove(0);
        (channel.state, channel.waiting_count)
    }

    #[tokio::test]
    async fn draws_a_board_from_the_text_of_a_report_that_has_none() {
        let env = Env::new();
        let card = reported(&env, None).await;
        assert_eq!(card.content.body.as_deref(), Some("Trois requêtes sont lentes."));
        let board = card.content.board.expect("board");
        let topics: Vec<_> = board
            .topics
            .iter()
            .map(|topic| (topic.title.as_str(), topic.text.as_str()))
            .collect();
        assert_eq!(
            topics,
            [("Recherche", "Aucun index sur le nom."), ("Export", "- lit tout")]
        );
        assert_eq!(board.text.as_deref(), Some(REPORT));
    }

    #[tokio::test]
    async fn keeps_the_board_the_agent_drew_and_puts_the_whole_report_behind() {
        let env = Env::new();
        let topic = |title: &str| json!({ "title": title, "level": "problem", "text": "Lente.", "action": "none" });
        let topics: Vec<_> = (0..10).map(|index| topic(&format!("Requête {index}"))).collect();
        let drawn = json!({ "title": "Audit", "conclusion": "Trois requêtes.", "level": "watch",
            "figures": [{ "value": "3", "label": "requêtes lentes" }, { "value": " ", "label": "vide" }],
            "topics": topics });
        let card = reported(&env, Some(drawn)).await;
        assert_eq!(card.content.title, "Audit");
        let board = card.content.board.expect("board");
        assert_eq!((board.level, board.figures.len()), (ReportLevel::Watch, 1));
        assert_eq!((board.topics.len(), &board.topics[0].action), (TOPIC_LIMIT, &None));
        assert_eq!(board.text.as_deref(), Some(REPORT));
    }

    #[tokio::test]
    async fn a_report_waits_for_the_master_until_he_answers_in_the_channel() {
        let env = Env::new();
        let card = reported(&env, None).await;
        assert_eq!(state(&env), (ChannelState::Report, 1));
        let channel_id = card.channel_id.expect("channel");
        env.service.settle_reports(&channel_id).expect("settled");
        assert_eq!(state(&env), (ChannelState::Done, 0));
    }

    #[tokio::test]
    async fn the_answer_to_a_report_goes_to_the_channel_and_not_to_the_finished_agent() {
        let env = Env::new();
        let card = reported(&env, None).await;
        let input = CardAnswerInput::Reply {
            text: "Commence par la recherche".to_owned(),
        };
        let words = env.service.answer_card(&card.id, input).await.expect("answer");
        let words = words.expect("words for the channel");
        assert_eq!(words.channel_id, card.channel_id);
        assert!(words.text.ends_with("Commence par la recherche"));
        assert_eq!(state(&env), (ChannelState::Done, 0));
    }

    #[tokio::test]
    async fn a_report_marked_as_read_wakes_nobody() {
        let env = Env::new();
        let card = reported(&env, None).await;
        let answer = env.service.answer_card(&card.id, CardAnswerInput::Approve).await;
        assert_eq!(answer.expect("read"), None);
        assert_eq!(state(&env), (ChannelState::Done, 0));
    }
}
