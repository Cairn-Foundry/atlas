// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the merge requests of an agent say: their names, how they stand, and the loop on their feedback.

use atlas_i18n::tr;

use crate::model::{
    AgentStatus, AgentStepView, AgentView, BrickSummary, Forge, MergeRequestState, MergeRequestView, PipelineState,
    StepState,
};

/// How each forge writes the number of a merge request: `#12` on GitHub, `!12` on GitLab.
pub fn number(request: &MergeRequestView) -> Option<String> {
    let mark = if request.forge == Some(Forge::Gitlab) { '!' } else { '#' };
    request.number.map(|number| format!("{mark}{number}"))
}

/// The repository and the number, such as `shop !12`; the host alone for a forge Atlas does not read.
pub fn reference(request: &MergeRequestView) -> String {
    let project = request.project.rsplit('/').next().unwrap_or(&request.project);
    number(request).map_or_else(|| project.to_owned(), |number| format!("{project} {number}"))
}

pub fn state_label(state: MergeRequestState) -> String {
    match state {
        MergeRequestState::Open => tr!("Ouverte", "Open"),
        MergeRequestState::Draft => tr!("Brouillon", "Draft"),
        MergeRequestState::Merged => tr!("Mergée", "Merged"),
        MergeRequestState::Closed => tr!("Fermée", "Closed"),
    }
}

pub fn pipeline_label(pipeline: PipelineState) -> String {
    match pipeline {
        PipelineState::None => tr!("Pas de pipeline", "No pipeline"),
        PipelineState::Running => tr!("Pipeline en cours", "Pipeline running"),
        PipelineState::Success => tr!("Pipeline verte", "Pipeline green"),
        PipelineState::Failed => tr!("Pipeline en échec", "Pipeline failed"),
        PipelineState::Canceled => tr!("Pipeline annulée", "Pipeline canceled"),
    }
}

/// Where the reading of a merge request stands: its open threads, or why there is nothing to say yet.
pub fn progress(request: &MergeRequestView) -> String {
    if request.forge.is_none() {
        return tr!("Forge non suivie par Atlas", "Forge not followed by Atlas");
    }
    if request.checked_at.is_none() {
        return tr!("Pas encore lue", "Not read yet");
    }
    let pending = match request.pending_threads {
        0 => None,
        1 => Some(tr!("1 thread à traiter", "1 thread to handle")),
        count => Some(tr!("{count} threads à traiter", "{count} threads to handle")),
    };
    let answered = match request.answered_threads {
        0 => None,
        1 => Some(tr!("1 répondu", "1 answered")),
        count => Some(tr!("{count} répondus", "{count} answered")),
    };
    match (pending, answered) {
        (Some(pending), Some(answered)) => format!("{pending}, {answered}"),
        (Some(text), None) | (None, Some(text)) => text,
        (None, None) => tr!("Aucun thread ouvert", "No open thread"),
    }
}

/// The pipeline of the merge requests taken together, the one that needs the eye most first.
pub fn worst_pipeline(requests: &[MergeRequestView]) -> Option<PipelineState> {
    [
        PipelineState::Failed,
        PipelineState::Running,
        PipelineState::Canceled,
        PipelineState::Success,
        PipelineState::None,
    ]
    .into_iter()
    .find(|pipeline| requests.iter().any(|request| request.pipeline == Some(*pipeline)))
}

/// The merge requests, those that need the eye first: a failed pipeline, then threads waiting, then the rest.
pub fn by_attention(requests: &[MergeRequestView]) -> Vec<&MergeRequestView> {
    let mut sorted: Vec<_> = requests.iter().collect();
    sorted.sort_by_key(|request| {
        if request.pipeline == Some(PipelineState::Failed) || request.read_error.is_some() {
            0
        } else if request.pending_threads > 0 {
            1
        } else if request.pipeline == Some(PipelineState::Running) {
            2
        } else {
            3
        }
    });
    sorted
}

/// Where the loop on the feedback of the merge requests stands for an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopPhase {
    Watching,
    Fixing,
    Held,
    Settled,
    Exhausted,
}

impl LoopPhase {
    pub fn label(self) -> String {
        match self {
            Self::Watching => tr!("Attend les retours", "Waiting for feedback"),
            Self::Fixing => tr!("Corrige les retours", "Fixing the feedback"),
            Self::Held => tr!("Vous attend", "Needs you"),
            Self::Settled => tr!("Plus aucun retour", "No feedback left"),
            Self::Exhausted => tr!("Des retours restent, à vous de décider", "Feedback left, your call"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct FeedbackLoop {
    pub phase: LoopPhase,
    /// The pass watched or fixed.
    pub pass: u32,
    pub max_passes: Option<u32>,
    /// What the daemon says of the watch, or why the master is needed.
    pub reason: Option<String>,
}

/// The loop of an agent whose workflow watches its merge requests, none when it does not. A step
/// between two passes fixes the feedback of the pass before it.
pub fn feedback_loop(agent: &AgentView, bricks: &[BrickSummary]) -> Option<FeedbackLoop> {
    let watch_of = |step: &AgentStepView| bricks.iter().find(|brick| brick.is_watch && brick.id == step.brick_id);
    let passes: Vec<_> = agent
        .steps
        .iter()
        .filter(|step| step.state != StepState::Skipped && watch_of(step).is_some())
        .collect();
    let last = passes.last()?;
    let max_passes = watch_of(passes.first()?)?.max_passes;
    let in_state = |state| passes.iter().find(|step| step.state == state);
    let (phase, pass, reason) = if let Some(current) = in_state(StepState::Current) {
        let is_held = matches!(agent.status, AgentStatus::Blocked | AgentStatus::Waiting);
        let phase = if is_held { LoopPhase::Held } else { LoopPhase::Watching };
        (phase, current.pass, agent.status_reason.clone())
    } else if let Some(next) = in_state(StepState::Upcoming) {
        in_state(StepState::Done)?;
        (LoopPhase::Fixing, next.pass.saturating_sub(1), None)
    } else if last.state == StepState::Done {
        let is_settled = last.findings.unwrap_or_default() == 0;
        let phase = if is_settled {
            LoopPhase::Settled
        } else {
            LoopPhase::Exhausted
        };
        (phase, last.pass, None)
    } else {
        return None;
    };
    Some(FeedbackLoop {
        phase,
        pass,
        max_passes,
        reason,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::factory::tests::agent;
    use crate::workflow::tests::{brick, step};

    fn request(changes: Value) -> MergeRequestView {
        let mut request = json!({ "url": "https://example.com/1", "forge": "gitlab", "project": "group/shop",
            "number": 12, "title": null, "state": "open", "pipeline": "success", "pendingThreads": 0,
            "answeredThreads": 0, "checkedAt": "2026-01-01T00:00:00Z", "readError": null });
        for (key, value) in changes.as_object().expect("an object of changes") {
            request[key] = value.clone();
        }
        serde_json::from_value(request).expect("a merge request")
    }

    #[test]
    fn names_a_merge_request_the_way_its_forge_does() {
        assert_eq!(reference(&request(json!({}))), "shop !12");
        assert_eq!(reference(&request(json!({ "forge": "github" }))), "shop #12");
        let unread = request(json!({ "forge": null, "number": null, "project": "git.example.com" }));
        assert_eq!(reference(&unread), "git.example.com");
    }

    #[test]
    fn the_worst_pipeline_speaks_for_all_and_sorts_first() {
        let requests = [
            request(json!({ "number": 1 })),
            request(json!({ "number": 2, "pendingThreads": 1 })),
            request(json!({ "number": 3, "pipeline": "failed" })),
        ];
        assert_eq!(worst_pipeline(&requests), Some(PipelineState::Failed));
        let order: Vec<_> = by_attention(&requests).iter().map(|request| request.number).collect();
        assert_eq!(order, [Some(3), Some(2), Some(1)]);
        assert_eq!(worst_pipeline(&[request(json!({ "pipeline": null }))]), None);
    }

    #[test]
    fn follows_the_loop_on_the_feedback() {
        let bricks = [brick("watch", &["answer"], true)];
        let phase = |status: &str, states: &[(&str, &str, u32)], findings: Option<u32>| {
            let mut agent = agent("a", json!({ "status": status }));
            agent.steps = states
                .iter()
                .map(|(brick, state, pass)| step(brick, brick, state, *pass))
                .collect();
            if let Some(last) = agent.steps.last_mut() {
                last.findings = findings;
            }
            feedback_loop(&agent, &bricks).map(|found| (found.phase, found.pass))
        };
        assert_eq!(phase("working", &[("watch", "upcoming", 1)], None), None);
        assert_eq!(
            phase("working", &[("watch", "current", 1)], None),
            Some((LoopPhase::Watching, 1))
        );
        assert_eq!(
            phase("blocked", &[("watch", "current", 2)], None),
            Some((LoopPhase::Held, 2))
        );
        let fixing = [("watch", "done", 1), ("answer", "current", 1), ("watch", "upcoming", 2)];
        assert_eq!(phase("working", &fixing, None), Some((LoopPhase::Fixing, 1)));
        assert_eq!(
            phase("done", &[("watch", "done", 3)], Some(0)),
            Some((LoopPhase::Settled, 3))
        );
        assert_eq!(
            phase("done", &[("watch", "done", 3)], Some(2)),
            Some((LoopPhase::Exhausted, 3))
        );
    }
}
