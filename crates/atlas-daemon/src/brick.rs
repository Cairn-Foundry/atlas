// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A brick: one file of the catalogue, a step the orchestrator can put in an agent's workflow.
//!
//! The JSON Schema the daemon writes next to the bricks, for editors and CI, is derived from the
//! type below; the rules of `validated` are the ones the daemon enforces.

use crate::language::{Language, tr};
use std::collections::HashSet;

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::contract::{Issue, is_brick_id};

/// Section of the agent's file that is not written by a brick: the user's note at launch.
pub const NOTE_SECTION: &str = "note";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BrickApproval {
    #[default]
    None,
    /// The bricks edited under an earlier version still say `master`.
    #[serde(alias = "master")]
    User,
    Orchestrator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

/// The stage of a ticket a brick stands for: on entering the brick, its agent moves the ticket of
/// the launch to the matching status of the forge. In the order a ticket goes through them, and
/// none is done: only the merge closes a ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TicketStatus {
    InProgress,
    InReview,
}

impl TicketStatus {
    /// The stage as the agent looks for it among the statuses of the forge.
    pub fn describe(self) -> &'static str {
        match self {
            Self::InProgress => "in progress (the work on the ticket has started)",
            Self::InReview => "in review (a merge request awaits its review)",
        }
    }
}

/// Field of the case file where a brick with a `ticketStatus` reports what became of the ticket.
pub const TICKET_STATUS_FIELD: &str = "ticketStatus";

/// How hard the model of a session reasons, the values Claude Code takes after `--effort`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Low, Self::Medium, Self::High, Self::Xhigh, Self::Max]
            .into_iter()
            .find(|effort| effort.as_str() == value)
    }
}

/// How long Claude Code keeps the prompt cache a session writes: a 5 minute write costs less, and
/// is lost after a longer pause between two turns.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum CacheTtl {
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
}

impl CacheTtl {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::OneHour => "1h",
        }
    }
}

/// Strict, so a misspelled key is refused instead of silently ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Brick {
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]*$"))]
    pub id: String,
    #[schemars(length(min = 1))]
    pub name: String,
    /// What the brick does and when to use it: all the orchestrator reads to assemble a workflow.
    #[schemars(length(min = 1))]
    pub description: String,
    /// What the user reads of the brick in the settings, in his language; without it he reads
    /// `name` and `description`, written for the orchestrator.
    #[serde(default)]
    pub labels: Option<BrickLabels>,
    /// Model of the brick's sessions; none for a brick the daemon runs itself (`watch`).
    #[serde(default)]
    pub model: String,
    /// Reasoning effort of the brick's sessions, over the one of `agentArgs`; without it, that one
    /// applies, else the default of Claude Code.
    #[serde(default)]
    pub effort: Option<Effort>,
    /// Prompt cache TTL of the brick's sessions; without it, one hour.
    #[serde(default)]
    pub cache_ttl: Option<CacheTtl>,
    /// Session group: consecutive bricks of the same group, model and effort share one Claude Code session.
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]*$"))]
    pub session: String,
    #[schemars(range(min = 1))]
    pub threshold_minutes: u32,
    /// Bricks of which at least one must come earlier in the agent's workflow; empty for none.
    #[serde(default)]
    #[schemars(inner(regex(pattern = "^[a-z][a-z0-9-]*$")))]
    pub requires: Vec<String>,
    /// Sections of the agent's file handed to the brick: brick ids, or `note` for the user's note.
    #[serde(default)]
    #[schemars(inner(regex(pattern = "^[a-z][a-z0-9-]*$")))]
    pub reads: Vec<String>,
    /// Who validates the end of the step.
    #[serde(default)]
    pub approval: BrickApproval,
    /// Whether the brick's sessions use subagents; required by `subagentTypes`.
    #[serde(default)]
    pub subagents: bool,
    /// Skills of the `skills` folder of Atlas the brick's session is given, on top of those of Claude Code.
    #[serde(default)]
    #[schemars(inner(regex(pattern = "^[a-z][a-z0-9-]*$")))]
    pub skills: Vec<String>,
    /// Subagents of the `subagents` folder of Atlas the brick's session is given; asks for `subagents`.
    #[serde(default)]
    #[schemars(inner(regex(pattern = "^[a-z][a-z0-9-]*$")))]
    pub subagent_types: Vec<String>,
    /// Whether the step may only close with everything committed: later steps read commits, not a dirty tree.
    #[serde(default)]
    pub requires_clean_tree: bool,
    /// Fields `complete_step` requires, each with what it must hold: the brick's section of the file.
    #[schemars(length(min = 1), inner(length(min = 1)), extend("propertyNames" = {"pattern": "^[a-z][A-Za-z0-9]*$"}))]
    pub writes: IndexMap<String, String>,
    /// What the agent is to do; none for a brick the daemon runs itself (`watch`).
    #[serde(default)]
    pub instructions: String,
    /// Whether each step of the brick opens a session of its own, never carrying on in one of its group.
    #[serde(default)]
    pub fresh_session: bool,
    /// Whether the step builds or runs the code: it waits for the dependencies Atlas installs in a new worktree.
    #[serde(default)]
    pub needs_dependencies: bool,
    /// Slash command the session starts with, for a brick driven by a user-invoked skill.
    #[serde(default)]
    #[schemars(length(min = 1))]
    pub command: Option<String>,
    /// Review bricks: passes allowed before the user is asked; without it, a review goes on until
    /// nothing is left at the threshold.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub max_passes: Option<u32>,
    /// Review bricks: severities that call for a correction and another pass.
    #[serde(default)]
    #[schemars(length(min = 1))]
    pub fail_on: Option<Vec<Severity>>,
    /// Review bricks: model of the passes after the first, which reread only the fix commits.
    #[serde(default)]
    #[schemars(length(min = 1))]
    pub later_pass_model: Option<String>,
    /// Review bricks: the brick that fixes the findings, or the bricks in order; the daemon
    /// alternates them with new passes.
    #[serde(default, deserialize_with = "one_or_many")]
    #[schemars(with = "Option<OneOrMany>")]
    pub fixed_by: Vec<String>,
    /// Run by the daemon itself, without a session: the step hands over at once the failed
    /// pipelines and the open threads of the merge requests of the agent, as findings.
    #[serde(default)]
    pub watch: Option<WatchSettings>,
    /// Bricks after which the daemon adds this one by itself, as long as it is in service: the
    /// user turns it off by disabling the brick. Without effect on a `watch` brick.
    #[serde(default)]
    #[schemars(inner(regex(pattern = "^[a-z][a-z0-9-]*$")))]
    pub follows: Vec<String>,
    /// Whether the step may only close once the agent answered each thread its section of the
    /// file hands over, with the `reply_to_thread` tool.
    #[serde(default)]
    pub answers_threads: bool,
    /// The stage of the ticket the brick stands for: on entering it, the agent moves the ticket
    /// of the launch to the matching status of the forge, when it finds exactly one.
    #[serde(default)]
    pub ticket_status: Option<TicketStatus>,
    /// Set from the list of disabled bricks, never from the brick's file: a disabled brick stays
    /// known to the agents that already have it, and is offered to no new workflow.
    #[serde(skip)]
    #[schemars(skip)]
    pub is_disabled: bool,
}

impl Brick {
    /// The prompt cache TTL the brick's sessions run with.
    pub fn effective_cache_ttl(&self) -> CacheTtl {
        self.cache_ttl.unwrap_or(CacheTtl::OneHour)
    }

    /// The fields `complete_step` requires, with what each must hold: those the brick writes, and
    /// the report on the ticket of a brick that moves it.
    pub fn expected_fields(&self) -> Vec<(&str, &str)> {
        let ticket = self.ticket_status.map(|_| {
            (
                TICKET_STATUS_FIELD,
                "The status the ticket was moved to and from which one, or why it was left as it is (no forge server, ticket not found, no single matching status, already at this stage or past it).",
            )
        });
        self.writes
            .iter()
            .map(|(field, expected)| (field.as_str(), expected.as_str()))
            .chain(ticket)
            .collect()
    }
}

/// The name and the description of a brick as the user reads them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrickLabels {
    pub name: Localized,
    pub description: Localized,
}

/// A text in each language Atlas speaks.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Localized {
    #[schemars(length(min = 1))]
    pub fr: String,
    #[schemars(length(min = 1))]
    pub en: String,
}

impl Localized {
    pub fn get(&self, language: Language) -> &str {
        match language {
            Language::Fr => &self.fr,
            Language::En => &self.en,
        }
    }

    fn trimmed(self) -> Self {
        Self {
            fr: self.fr.trim().to_owned(),
            en: self.en.trim().to_owned(),
        }
    }

    fn is_complete(&self) -> bool {
        !self.fr.is_empty() && !self.en.is_empty()
    }
}

/// When the daemon plans a `watch` brick on a delivered agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WatchSettings {
    /// Minutes without any new comment before it does, so that the reviewers (bots included) are
    /// done writing.
    #[serde(default = "default_quiet_minutes")]
    #[schemars(range(min = 1))]
    pub quiet_minutes: u32,
}

fn default_quiet_minutes() -> u32 {
    5
}

/// One brick id or several, as `fixedBy` takes them.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum OneOrMany {
    One(#[schemars(regex(pattern = "^[a-z][a-z0-9-]*$"))] String),
    Many(#[schemars(inner(regex(pattern = "^[a-z][a-z0-9-]*$")), length(min = 1))] Vec<String>),
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(match Option::<OneOrMany>::deserialize(deserializer)? {
        None => Vec::new(),
        Some(OneOrMany::One(id)) => vec![id],
        Some(OneOrMany::Many(ids)) => ids,
    })
}

fn is_field_name(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|character| character.is_ascii_alphanumeric())
}

fn id_rule() -> String {
    tr!(
        "lettres minuscules, chiffres et tirets",
        "lowercase letters, digits and dashes"
    )
}

impl Brick {
    /// The name the user reads, in `language`.
    pub fn label_name(&self, language: Language) -> &str {
        self.labels
            .as_ref()
            .map_or(&self.name, |labels| labels.name.get(language))
    }

    /// The description the user reads, in `language`.
    pub fn label_description(&self, language: Language) -> &str {
        self.labels
            .as_ref()
            .map_or(&self.description, |labels| labels.description.get(language))
    }

    /// The brick with its free texts trimmed, or what is wrong with it.
    pub fn validated(mut self) -> Result<Self, Vec<Issue>> {
        self.description = self.description.trim().to_owned();
        self.labels = self.labels.map(|labels| BrickLabels {
            name: labels.name.trimmed(),
            description: labels.description.trimmed(),
        });
        self.instructions = self.instructions.trim().to_owned();
        self.command = self.command.map(|command| command.trim().to_owned());

        let mut issues = Vec::new();
        let mut require = |is_valid: bool, path: &str, message: &str| {
            if !is_valid {
                issues.push(Issue::new(path, message));
            }
        };
        require(is_brick_id(&self.id), "id", &id_rule());
        require(!self.name.is_empty(), "name", &tr!("texte vide", "empty text"));
        if let Some(labels) = &self.labels {
            let empty = tr!("un texte par langue, fr et en", "one text per language, fr and en");
            require(labels.name.is_complete(), "labels.name", &empty);
            require(labels.description.is_complete(), "labels.description", &empty);
        }
        require(
            !self.description.is_empty(),
            "description",
            &tr!("texte vide", "empty text"),
        );
        let is_watch = self.watch.is_some();
        require(
            is_watch || !self.model.is_empty(),
            "model",
            &tr!("texte vide", "empty text"),
        );
        require(is_brick_id(&self.session), "session", &id_rule());
        require(
            self.threshold_minutes > 0,
            "thresholdMinutes",
            &tr!("entier positif attendu", "positive integer expected"),
        );
        require(self.requires.iter().all(|id| is_brick_id(id)), "requires", &id_rule());
        require(self.reads.iter().all(|id| is_brick_id(id)), "reads", &id_rule());
        require(self.skills.iter().all(|name| is_brick_id(name)), "skills", &id_rule());
        require(
            self.subagent_types.iter().all(|name| is_brick_id(name)),
            "subagentTypes",
            &id_rule(),
        );
        require(
            self.subagent_types.is_empty() || self.subagents,
            "subagentTypes",
            &tr!("subagentTypes demande subagents", "subagentTypes requires subagents"),
        );
        require(
            !self.writes.is_empty(),
            "writes",
            &tr!("au moins un champ", "at least one field"),
        );
        require(
            self.writes.keys().all(|field| is_field_name(field)),
            "writes",
            &tr!("nom de champ en camelCase", "field name in camelCase"),
        );
        require(
            self.writes.values().all(|expected| !expected.is_empty()),
            "writes",
            &tr!("texte vide", "empty text"),
        );
        require(
            is_watch || !self.instructions.is_empty(),
            "instructions",
            &tr!("texte vide", "empty text"),
        );
        require(
            self.watch.is_none_or(|watch| watch.quiet_minutes > 0),
            "watch.quietMinutes",
            &tr!("entier positif attendu", "positive integer expected"),
        );
        require(
            !is_watch || (self.command.is_none() && !self.subagents && self.skills.is_empty()),
            "watch",
            &tr!(
                "une brique watch n'a pas de session : ni command, ni subagents, ni skills",
                "a watch brick has no session: no command, subagents or skills"
            ),
        );
        require(self.follows.iter().all(|id| is_brick_id(id)), "follows", &id_rule());
        require(
            self.command.as_deref() != Some(""),
            "command",
            &tr!("texte vide", "empty text"),
        );
        require(
            self.max_passes != Some(0),
            "maxPasses",
            &tr!("entier positif attendu", "positive integer expected"),
        );
        require(
            self.fail_on.as_ref().is_none_or(|severities| !severities.is_empty()),
            "failOn",
            &tr!("au moins une gravité", "at least one severity"),
        );
        require(
            self.later_pass_model.as_deref() != Some(""),
            "laterPassModel",
            &tr!("texte vide", "empty text"),
        );
        require(self.fixed_by.iter().all(|id| is_brick_id(id)), "fixedBy", &id_rule());
        require(
            !self.requires.contains(&self.id),
            "requires",
            &tr!(
                "une brique ne peut pas s'exiger elle-même",
                "a brick cannot require itself"
            ),
        );
        require(
            self.later_pass_model.is_none() || self.fail_on.is_some(),
            "laterPassModel",
            &tr!("laterPassModel demande failOn", "laterPassModel requires failOn"),
        );
        require(
            self.fixed_by.is_empty() || self.fail_on.is_some() || is_watch,
            "failOn",
            &tr!("fixedBy demande failOn", "fixedBy requires failOn"),
        );
        require(
            self.fixed_by.is_empty() || !is_watch || self.max_passes.is_some(),
            "maxPasses",
            &tr!("fixedBy demande maxPasses", "fixedBy requires maxPasses"),
        );
        require(
            self.ticket_status.is_none() || !is_watch,
            "ticketStatus",
            &tr!(
                "une brique watch n'a pas de session pour déplacer le ticket",
                "a watch brick has no session to move the ticket"
            ),
        );
        require(
            !self.writes.contains_key(TICKET_STATUS_FIELD),
            "writes",
            &tr!(
                "ticketStatus est le champ du compte rendu sur le ticket : choisis un autre nom",
                "ticketStatus is the field of the report on the ticket: pick another name"
            ),
        );
        if issues.is_empty() { Ok(self) } else { Err(issues) }
    }
}

/// Problems that only show with the whole catalogue in hand: duplicate ids, references to unknown
/// bricks, and bricks in service that depend on disabled ones.
pub fn catalogue_issues(bricks: &[Brick]) -> Vec<String> {
    let mut issues = Vec::new();
    let mut ids = HashSet::new();
    for brick in bricks {
        if !ids.insert(brick.id.as_str()) {
            issues.push(tr!("id de brique en double : {}", "duplicate brick id: {}", brick.id));
        }
    }
    for brick in bricks {
        for required in brick
            .requires
            .iter()
            .filter(|required| !ids.contains(required.as_str()))
        {
            issues.push(tr!(
                "{} : requires cite une brique inconnue ({required})",
                "{}: requires names an unknown brick ({required})",
                brick.id
            ));
        }
        for fixed_by in brick
            .fixed_by
            .iter()
            .filter(|fixed_by| !ids.contains(fixed_by.as_str()))
        {
            issues.push(tr!(
                "{} : fixedBy cite une brique inconnue ({fixed_by})",
                "{}: fixedBy names an unknown brick ({fixed_by})",
                brick.id
            ));
        }
        for followed in brick.follows.iter().filter(|followed| !ids.contains(followed.as_str())) {
            issues.push(tr!(
                "{} : follows cite une brique inconnue ({followed})",
                "{}: follows names an unknown brick ({followed})",
                brick.id
            ));
        }
        for section in brick
            .reads
            .iter()
            .filter(|section| *section != NOTE_SECTION && !ids.contains(section.as_str()))
        {
            issues.push(tr!(
                "{} : reads cite une section inconnue ({section})",
                "{}: reads names an unknown section ({section})",
                brick.id
            ));
        }
    }
    let is_disabled = |id: &str| bricks.iter().any(|brick| brick.id == id && brick.is_disabled);
    for brick in bricks.iter().filter(|brick| !brick.is_disabled) {
        if !brick.requires.is_empty() && brick.requires.iter().all(|required| is_disabled(required)) {
            issues.push(tr!(
                "{} : toutes les briques de requires sont désactivées ({})",
                "{}: every brick of requires is disabled ({})",
                brick.id,
                brick.requires.join(", ")
            ));
        }
        for fixed_by in brick.fixed_by.iter().filter(|fixed_by| is_disabled(fixed_by)) {
            issues.push(tr!(
                "{} : fixedBy cite une brique désactivée ({fixed_by})",
                "{}: fixedBy names a disabled brick ({fixed_by})",
                brick.id
            ));
        }
    }
    issues
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn brick(yaml: &str) -> Result<Brick, Vec<Issue>> {
        serde_yaml_ng::from_str::<Brick>(yaml).expect("yaml").validated()
    }

    const MINIMAL: &str = "id: plan\nname: Plan\ndescription: Un plan\nmodel: opus\nsession: build\nthresholdMinutes: 10\nwrites: { plan: Le plan }\ninstructions: Planifie\n";

    #[test]
    fn fills_the_defaults_of_a_minimal_brick() {
        let brick = brick(MINIMAL).expect("brick");
        assert_eq!(brick.approval, BrickApproval::None);
        assert!(brick.requires.is_empty() && !brick.subagents && !brick.fresh_session);
        assert!(brick.skills.is_empty() && brick.subagent_types.is_empty());
        assert_eq!(brick.command, None);
    }

    #[test]
    fn reads_the_approval_of_a_brick_edited_under_an_earlier_version() {
        let brick = brick(&format!("{MINIMAL}approval: master\n")).expect("brick");
        assert_eq!(brick.approval, BrickApproval::User);
    }

    #[test]
    fn speaks_to_the_user_in_his_language_and_falls_back_on_the_name() {
        assert_eq!(brick(MINIMAL).expect("brick").label_name(Language::Fr), "Plan");
        let labelled = brick(&format!(
            "{MINIMAL}labels:\n  name: {{ fr: ' Plan détaillé ', en: Detailed plan }}\n  description: {{ fr: Un plan, en: A plan }}\n"
        ))
        .expect("brick");
        assert_eq!(labelled.label_name(Language::Fr), "Plan détaillé");
        assert_eq!(labelled.label_description(Language::En), "A plan");
        let issues = brick(&format!(
            "{MINIMAL}labels:\n  name: {{ fr: '', en: Plan }}\n  description: {{ fr: Un plan, en: A plan }}\n"
        ))
        .expect_err("issues");
        let paths: Vec<&str> = issues.iter().map(|issue| issue.path.as_str()).collect();
        assert_eq!(paths, ["labels.name"]);
    }

    #[test]
    fn takes_a_known_reasoning_effort_and_lists_them_in_the_schema() {
        assert_eq!(brick(MINIMAL).expect("brick").effort, None);
        let efforts = [
            ("low", Effort::Low),
            ("medium", Effort::Medium),
            ("high", Effort::High),
            ("xhigh", Effort::Xhigh),
            ("max", Effort::Max),
        ];
        for (name, effort) in efforts {
            let parsed = brick(&format!("{MINIMAL}effort: {name}\n")).expect(name).effort;
            assert_eq!(parsed, Some(effort));
        }
        let error = serde_yaml_ng::from_str::<Brick>(&format!("{MINIMAL}effort: extreme\n")).expect_err("effort");
        assert!(error.to_string().contains("extreme"), "{error}");
        let schema = serde_json::to_value(schemars::schema_for!(Brick)).expect("schema");
        assert_eq!(
            schema["$defs"]["Effort"]["enum"],
            serde_json::json!(efforts.map(|(name, _)| name))
        );
    }

    #[test]
    fn takes_a_cache_ttl_of_five_minutes_or_one_hour_and_lists_them_in_the_schema() {
        assert_eq!(brick(MINIMAL).expect("brick").cache_ttl, None);
        for (name, ttl) in [("5m", CacheTtl::FiveMinutes), ("1h", CacheTtl::OneHour)] {
            let parsed = brick(&format!("{MINIMAL}cacheTtl: {name}\n")).expect(name).cache_ttl;
            assert_eq!(parsed, Some(ttl));
        }
        let error = serde_yaml_ng::from_str::<Brick>(&format!("{MINIMAL}cacheTtl: 30m\n")).expect_err("cacheTtl");
        assert!(error.to_string().contains("30m"), "{error}");
        let schema = serde_json::to_value(schemars::schema_for!(Brick)).expect("schema");
        assert_eq!(schema["$defs"]["CacheTtl"]["enum"], serde_json::json!(["5m", "1h"]));
    }

    #[test]
    fn refuses_a_misspelled_key() {
        let error = serde_yaml_ng::from_str::<Brick>(&format!("{MINIMAL}treshold: 3\n")).expect_err("unknown key");
        assert!(error.to_string().contains("treshold"), "{error}");
    }

    #[test]
    fn names_each_invalid_field() {
        let yaml = MINIMAL
            .replace("id: plan", "id: Plan")
            .replace("thresholdMinutes: 10", "thresholdMinutes: 0");
        let issues = brick(&format!(
            "{yaml}requires: [Plan]\nfailOn: [high]\nfixedBy: correction\n"
        ))
        .expect_err("issues");
        let paths: Vec<&str> = issues.iter().map(|issue| issue.path.as_str()).collect();
        assert_eq!(paths, ["id", "thresholdMinutes", "requires", "requires"]);
    }

    #[test]
    fn refuses_review_options_without_what_they_depend_on() {
        let issues = brick(&format!("{MINIMAL}laterPassModel: sonnet\nfixedBy: correction\n")).expect_err("issues");
        let messages: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
        assert_eq!(messages, ["laterPassModel demande failOn", "fixedBy demande failOn"]);
    }

    #[test]
    fn refuses_subagent_types_on_a_brick_without_subagents() {
        let issues = brick(&format!("{MINIMAL}skills: [Deep]\nsubagentTypes: [minos]\n")).expect_err("issues");
        let messages: Vec<(&str, &str)> = issues
            .iter()
            .map(|issue| (issue.path.as_str(), issue.message.as_str()))
            .collect();
        assert_eq!(
            messages,
            [
                ("skills", id_rule().as_str()),
                ("subagentTypes", "subagentTypes demande subagents")
            ]
        );
    }

    #[test]
    fn finds_duplicates_and_unknown_references_across_the_catalogue() {
        let plan = brick(MINIMAL).expect("plan");
        let review = brick(&format!(
            "{}requires: [ghost]\nreads: [note, phantom]\nmaxPasses: 2\nfailOn: [high]\nfixedBy: nowhere\n",
            MINIMAL.replace("id: plan", "id: review")
        ))
        .expect("review");
        assert_eq!(
            catalogue_issues(&[plan.clone(), plan, review]),
            [
                "id de brique en double : plan",
                "review : requires cite une brique inconnue (ghost)",
                "review : fixedBy cite une brique inconnue (nowhere)",
                "review : reads cite une section inconnue (phantom)",
            ]
        );
    }

    #[test]
    fn refuses_to_disable_what_a_brick_in_service_depends_on() {
        let mut qualification = brick(&MINIMAL.replace("id: plan", "id: qualification")).expect("qualification");
        let mut correction = brick(&MINIMAL.replace("id: plan", "id: correction")).expect("correction");
        let plan = brick(&format!("{MINIMAL}requires: [qualification]\n")).expect("plan");
        let review = brick(&format!(
            "{}maxPasses: 2\nfailOn: [high]\nfixedBy: correction\n",
            MINIMAL.replace("id: plan", "id: review")
        ))
        .expect("review");
        qualification.is_disabled = true;
        correction.is_disabled = true;
        let mut bricks = vec![qualification, correction, plan, review];
        assert_eq!(
            catalogue_issues(&bricks),
            [
                "plan : toutes les briques de requires sont désactivées (qualification)",
                "review : fixedBy cite une brique désactivée (correction)",
            ]
        );
        // Disabled too, they no longer count.
        bricks[2].is_disabled = true;
        bricks[3].is_disabled = true;
        assert!(catalogue_issues(&bricks).is_empty());
    }

    #[test]
    fn takes_one_brick_or_several_to_fix_the_findings() {
        let review = format!(
            "{}maxPasses: 2\nfailOn: [high]\n",
            MINIMAL.replace("id: plan", "id: review")
        );
        assert_eq!(
            brick(&format!("{review}fixedBy: correction\n")).expect("one").fixed_by,
            ["correction"]
        );
        assert_eq!(
            brick(&format!("{review}fixedBy: [address-threads, ship]\n"))
                .expect("several")
                .fixed_by,
            ["address-threads", "ship"]
        );
    }

    #[test]
    fn asks_a_brick_that_moves_the_ticket_for_a_report_on_it() {
        assert_eq!(brick(MINIMAL).expect("brick").expected_fields(), [("plan", "Le plan")]);
        let moving = brick(&format!("{MINIMAL}ticketStatus: in_review\n")).expect("brick");
        assert_eq!(moving.ticket_status, Some(TicketStatus::InReview));
        let fields: Vec<&str> = moving.expected_fields().iter().map(|(field, _)| *field).collect();
        assert_eq!(fields, ["plan", TICKET_STATUS_FIELD]);
        let error = serde_yaml_ng::from_str::<Brick>(&format!("{MINIMAL}ticketStatus: done\n")).expect_err("done");
        assert!(error.to_string().contains("done"), "{error}");
        let issues = brick(&MINIMAL.replace("plan: Le plan", "ticketStatus: Le ticket")).expect_err("issues");
        assert_eq!(issues[0].path, "writes");
        let watch = "id: mr-watch\nname: Watch\ndescription: Attend\nsession: watch\nthresholdMinutes: 60\nwrites: { feedback: Retours }\nwatch: {}\nticketStatus: in_review\n";
        assert_eq!(brick(watch).expect_err("watch")[0].path, "ticketStatus");
    }

    #[test]
    fn runs_a_watch_brick_without_a_model_nor_instructions_but_never_with_a_session_of_its_own() {
        let watch = "id: mr-watch\nname: Watch\ndescription: Attend\nsession: watch\nthresholdMinutes: 60\nwrites: { feedback: Retours }\nwatch: {}\nmaxPasses: 3\nfixedBy: [address-threads, ship]\n";
        let brick_ok = brick(watch).expect("watch");
        assert_eq!(brick_ok.watch.map(|watch| watch.quiet_minutes), Some(5));
        let issues = brick(&format!("{watch}subagents: true\n")).expect_err("session");
        assert_eq!(issues[0].path, "watch");
        let issues = brick(&watch.replace("maxPasses: 3\n", "")).expect_err("passes");
        assert_eq!(issues[0].message, "fixedBy demande maxPasses");
        // Without watch, the model and the instructions stay required.
        let issues = brick(
            &MINIMAL
                .replace("model: opus\n", "")
                .replace("instructions: Planifie\n", ""),
        )
        .expect_err("agent");
        let paths: Vec<&str> = issues.iter().map(|issue| issue.path.as_str()).collect();
        assert_eq!(paths, ["model", "instructions"]);
    }
}
