// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings the master changes by asking or with a click: their names, their bounds, the scope
//! that wins, and the ones only his click may widen.

use std::ops::RangeInclusive;

use atlas_link::settings::{self, ALLOW, ASK, OFF, ON, label};

use crate::contract::{
    CardContent, CardKind, MessageAction, MessageTopic, OnboardingStep, SettingInput, SettingScope, SettingView,
    UndoTarget,
};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::store::{AgentRecord, CONVERTED_KEY, ChannelRecord, MessageExtras, NewCard, SettingChange};

use super::{AgentService, Event};

const ONBOARDING_KEY: &str = "onboarding.step";
const EVERYWHERE: &str = "";
const PROJECT_PREFIX: &str = "project:";
const CHANNEL_PREFIX: &str = "channel:";
const INSTRUCTIONS_MAX_CHARS: usize = 2000;
const MODEL_MAX_CHARS: usize = 100;

/// What a setting takes.
enum Values {
    OneOf(&'static [&'static str]),
    Number(RangeInclusive<u32>),
    Text(usize),
}

struct Setting {
    key: &'static str,
    default: &'static str,
    values: Values,
    /// Whether a higher value, `allow` or `on` lets Atlas do more without asking.
    is_widening: bool,
}

const fn setting(key: &'static str, default: &'static str, values: Values) -> Setting {
    Setting {
        key,
        default,
        values,
        is_widening: false,
    }
}

const fn permission(key: &'static str) -> Setting {
    Setting {
        key,
        default: ASK,
        values: Values::OneOf(&[ASK, ALLOW]),
        is_widening: true,
    }
}

const fn freedom(key: &'static str) -> Setting {
    Setting {
        key,
        default: ON,
        values: Values::OneOf(&[OFF, ON]),
        is_widening: true,
    }
}

const fn bound(key: &'static str, default: &'static str, bounds: RangeInclusive<u32>) -> Setting {
    Setting {
        key,
        default,
        values: Values::Number(bounds),
        is_widening: true,
    }
}

const SETTINGS: [Setting; 34] = [
    setting(settings::TONE_STYLE, settings::DIRECT, Values::OneOf(&settings::STYLES)),
    setting(
        settings::TONE_ADDRESS,
        settings::FORMAL,
        Values::OneOf(&settings::ADDRESSES),
    ),
    setting(settings::INSTRUCTIONS, "", Values::Text(INSTRUCTIONS_MAX_CHARS)),
    permission(settings::ALLOW_MERGE),
    permission(settings::ALLOW_WRITE),
    permission(settings::ALLOW_INSTALL),
    permission(settings::ALLOW_DELETE),
    permission(settings::ALLOW_LAUNCH),
    freedom(settings::EXPLORE),
    freedom(settings::FIXES),
    freedom(settings::POOL),
    freedom(settings::ADVISED),
    freedom(settings::RESUME),
    // Off, Atlas only notes what it would have approved: the master compares before he turns it on.
    Setting {
        default: OFF,
        ..freedom(settings::APPROVE)
    },
    freedom(settings::FEEDBACK),
    // Off, no text written by others comes in without the master asking for it.
    Setting {
        default: OFF,
        ..freedom(settings::ISSUES)
    },
    freedom(settings::REVIEWER),
    freedom(settings::REVIEWS),
    freedom(settings::TICKETS),
    bound(settings::SESSIONS, "3", settings::SESSION_BOUNDS),
    bound(settings::TO_REVIEW, "3", settings::TO_REVIEW_BOUNDS),
    setting(settings::MAIN_MODEL, "sonnet", Values::Text(MODEL_MAX_CHARS)),
    setting(settings::CHANNEL_MODEL, "opus", Values::Text(MODEL_MAX_CHARS)),
    setting(settings::NEWS_MODEL, "haiku", Values::Text(MODEL_MAX_CHARS)),
    setting(settings::MERGED_DAYS, "2", Values::Number(1..=90)),
    setting(settings::QUIET_DAYS, "7", Values::Number(1..=365)),
    bound(settings::QUOTA_FIVE_HOUR, "80", settings::QUOTA_BOUNDS),
    bound(settings::QUOTA_WEEK_START, "50", settings::QUOTA_BOUNDS),
    bound(settings::QUOTA_WEEK_MAX, "90", settings::QUOTA_BOUNDS),
    setting(settings::DELETE_BRANCH, OFF, Values::OneOf(&[OFF, ON])),
    setting(settings::SQUASH, OFF, Values::OneOf(&[OFF, ON])),
    setting(
        settings::NOTIFICATIONS,
        settings::ALL,
        Values::OneOf(&[settings::ALL, settings::NONE]),
    ),
    setting(settings::KEEP_AWAKE, OFF, Values::OneOf(&settings::AWAKE_MODES)),
    setting(settings::KEEP_AWAKE_NOW, OFF, Values::OneOf(&[OFF, ON])),
];

fn find(key: &str) -> Result<&'static Setting> {
    match SETTINGS.iter().find(|setting| setting.key == key) {
        Some(setting) => Ok(setting),
        None => refuse!(
            "réglage inconnu : {key} (connus : {})",
            "unknown setting: {key} (known: {})",
            SETTINGS.map(|setting| setting.key).join(", ")
        ),
    }
}

fn checked(setting: &Setting, value: &str) -> Result<String> {
    let value = value.trim();
    let is_valid = match &setting.values {
        Values::OneOf(names) => names.contains(&value),
        Values::Number(bounds) => value.parse::<u32>().is_ok_and(|number| bounds.contains(&number)),
        Values::Text(most) => value.chars().count() <= *most,
    };
    if is_valid {
        return Ok(value.to_owned());
    }
    let expected = match &setting.values {
        Values::OneOf(names) => names.join(", "),
        Values::Number(bounds) => tr!("de {} à {}", "from {} to {}", bounds.start(), bounds.end()),
        Values::Text(most) => tr!("{most} caractères au plus", "{most} characters at most"),
    };
    refuse!(
        "{} : valeur refusée ({value}), attendu : {expected}",
        "{}: value refused ({value}), expected: {expected}",
        setting.key
    )
}

fn value_label(value: Option<&str>) -> String {
    match value {
        None => tr!("par défaut", "default"),
        Some(ASK) => tr!("demander", "ask"),
        Some(ALLOW) => tr!("sans demander", "without asking"),
        Some(ON | settings::ALL) => tr!("activé", "on"),
        Some(OFF | settings::NONE) => tr!("coupé", "off"),
        Some(settings::MANUAL) => tr!("manuel", "manual"),
        Some(settings::AUTO) => tr!("auto", "auto"),
        Some(settings::DIRECT) => tr!("direct", "direct"),
        Some(settings::DETAILED) => tr!("détaillé", "detailed"),
        Some(settings::WARM) => tr!("chaleureux", "warm"),
        Some(settings::FORMAL) => tr!("vous", "formal"),
        Some(settings::INFORMAL) => tr!("tu", "informal"),
        Some("") => tr!("aucune", "none"),
        Some(value) => value.to_owned(),
    }
}

impl AgentService {
    fn scope_key(&self, scope: &SettingScope) -> Result<String> {
        match scope {
            SettingScope::Everywhere => Ok(EVERYWHERE.to_owned()),
            SettingScope::Project { name } => match self.projects().find_by_reference(name)? {
                Some(repo) => Ok(format!("{PROJECT_PREFIX}{}", repo.path)),
                None => refuse!("projet inconnu : {name}", "unknown project: {name}"),
            },
            SettingScope::Channel { id } => Ok(format!("{CHANNEL_PREFIX}{}", self.store().require_channel(id)?.id)),
        }
    }

    /// The scope a stored key names; none when its project is no longer declared.
    fn scope_of(&self, key: &str) -> Result<Option<SettingScope>> {
        if let Some(path) = key.strip_prefix(PROJECT_PREFIX) {
            let repo = self.projects().find_by_path(path)?;
            return Ok(repo.map(|repo| SettingScope::Project { name: repo.name }));
        }
        Ok(Some(match key.strip_prefix(CHANNEL_PREFIX) {
            Some(id) => SettingScope::Channel { id: id.to_owned() },
            None => SettingScope::Everywhere,
        }))
    }

    fn default_of(&self, setting: &Setting) -> String {
        if setting.key == settings::MAIN_MODEL {
            return self.0.deps.config.orchestrator_model.clone();
        }
        setting.default.to_owned()
    }

    /// The value that holds for a channel, or everywhere without one: the most precise scope wins.
    pub fn setting(&self, key: &str, channel: Option<&ChannelRecord>) -> Result<String> {
        let own = channel.map(|channel| format!("{CHANNEL_PREFIX}{}", channel.id));
        self.scoped_setting(key, own, channel.and_then(|channel| channel.repo_path.as_deref()))
    }

    fn scoped_setting(&self, key: &str, channel_scope: Option<String>, repo_path: Option<&str>) -> Result<String> {
        let setting = find(key)?;
        let project_scope = repo_path.map(|path| format!("{PROJECT_PREFIX}{path}"));
        for scope in [channel_scope, project_scope, Some(EVERYWHERE.to_owned())]
            .into_iter()
            .flatten()
        {
            if let Some(value) = self.store().get_setting(&scope, key)? {
                return Ok(value);
            }
        }
        Ok(self.default_of(setting))
    }

    pub fn number_setting(&self, key: &str) -> Result<u32> {
        // Checked when it was written.
        Ok(self.setting(key, None)?.parse().unwrap_or(1))
    }

    /// Whether what a switch controls is on for a channel, or everywhere without one.
    pub fn is_on(&self, key: &str, channel: Option<&ChannelRecord>) -> Result<bool> {
        Ok(self.setting(key, channel)? == ON)
    }

    /// The same for the project at `repo_path`, or everywhere without one.
    pub fn is_on_in(&self, key: &str, repo_path: Option<&str>) -> Result<bool> {
        Ok(self.scoped_setting(key, None, repo_path)? == ON)
    }

    /// The same for the work of an agent, in its own project when it has no channel.
    pub fn is_on_for(&self, key: &str, agent: &AgentRecord) -> Result<bool> {
        let channel = match &agent.channel {
            Some(channel) => self.store().get_channel(&channel.id)?,
            None => None,
        };
        self.is_on(key, channel.as_ref())
    }

    /// Every setting for everywhere, then the ones a project or a channel sets for itself.
    pub fn setting_views(&self) -> Result<Vec<SettingView>> {
        let mut views = Vec::new();
        for setting in &SETTINGS {
            views.push(SettingView {
                key: setting.key.to_owned(),
                value: self.setting(setting.key, None)?,
                scope: SettingScope::Everywhere,
            });
        }
        for (scope, key, value) in self.store().list_settings()? {
            if scope == EVERYWHERE {
                continue;
            }
            if let Some(scope) = self.scope_of(&scope)? {
                views.push(SettingView { key, value, scope });
            }
        }
        Ok(views)
    }

    /// The master sets a value himself: it holds at once.
    pub fn set_setting(&self, input: &SettingInput) -> Result<SettingChange> {
        let setting = find(&input.key)?;
        let value = input
            .value
            .as_deref()
            .map(|value| checked(setting, value))
            .transpose()?;
        let scope = self.scope_key(&input.scope)?;
        let change = self.store().set_setting(&scope, setting.key, value.as_deref())?;
        self.emit(Event::Settings);
        self.emit(Event::Quota);
        Ok(change)
    }

    fn is_widening(&self, setting: &Setting, scope: &str, value: Option<&str>) -> Result<bool> {
        if !setting.is_widening {
            return Ok(false);
        }
        let default = self.default_of(setting);
        let before = match self.store().get_setting(scope, setting.key)? {
            Some(value) => value,
            // What the scope falls back on is not worked out: allowing anything there is widening.
            None if scope != EVERYWHERE => return Ok(!matches!(value, None | Some(ASK | OFF))),
            None => default.clone(),
        };
        let after = value.unwrap_or(&default);
        Ok(match &setting.values {
            Values::Number(..) => after.parse::<u32>().unwrap_or(0) > before.parse::<u32>().unwrap_or(0),
            _ => matches!(after, ALLOW | ON) && after != before,
        })
    }

    /// The main session, or the session of a channel, changes a setting the master asked for. One
    /// that lets Atlas do more waits for his click on a card.
    pub fn ask_setting(&self, input: SettingInput, thread: Option<&str>) -> Result<String> {
        let setting = find(&input.key)?;
        let value = input
            .value
            .as_deref()
            .map(|value| checked(setting, value))
            .transpose()?;
        let scope = self.scope_key(&input.scope)?;
        let before = self.store().get_setting(&scope, setting.key)?;
        let title = tr!(
            "{} : {} -> {}",
            "{}: {} -> {}",
            label(setting.key),
            value_label(Some(before.as_deref().unwrap_or(&self.default_of(setting)))),
            value_label(value.as_deref())
        );
        if self.is_widening(setting, &scope, value.as_deref())? {
            let card = NewCard {
                channel_id: thread.map(str::to_owned),
                agent_id: None,
                kind: CardKind::Setting,
                content: CardContent {
                    title,
                    body: Some(tr!(
                        "Ce réglage me laisse faire plus sans vous demander : il ne change que si vous l'acceptez.",
                        "This setting lets me do more without asking you: it only changes if you accept it."
                    )),
                    setting: Some(SettingInput { value, ..input }),
                    ..CardContent::default()
                },
            };
            self.post_card_message(card, "")?;
            return Ok("This lets Atlas do more without asking: a card was shown to the master, only his click applies it. Say so, do not announce it as done.".to_owned());
        }
        let change = self.set_setting(&SettingInput { value, ..input })?;
        let extras = MessageExtras {
            actions: vec![MessageAction::Undo {
                target: UndoTarget::Setting { change_id: change.id },
                is_undone: false,
            }],
            channel_id: thread.map(str::to_owned),
            ..MessageExtras::notice(MessageTopic::Setting)
        };
        self.post_message(&title, None, extras)?;
        Ok(format!(
            "Setting changed, and shown to the master with an undo: {title}"
        ))
    }

    /// Goes back to the value a change replaced, unless the setting changed again since.
    pub(super) fn undo_setting(&self, change_id: &str) -> Result<()> {
        let Some(change) = self
            .store()
            .get_setting_change(change_id)?
            .filter(|change| !change.is_undone)
        else {
            refuse!("ce réglage est déjà annulé", "this setting is already undone");
        };
        if self.store().get_setting(&change.scope, &change.key)? != change.after {
            refuse!(
                "ce réglage a encore changé depuis : changez-le directement",
                "this setting changed again since: change it directly"
            );
        }
        self.store()
            .set_setting(&change.scope, &change.key, change.before.as_deref())?;
        self.store().mark_setting_undone(change_id)?;
        self.emit(Event::Settings);
        self.emit(Event::Quota);
        Ok(())
    }

    /// How the master wants to be spoken to, in English for the sessions that answer him.
    pub fn preferences(&self, channel: Option<&ChannelRecord>) -> Result<String> {
        let style = match self.setting(settings::TONE_STYLE, channel)?.as_str() {
            settings::DETAILED => "Give the reasons and what was checked, still without filler.",
            settings::WARM => "Same content as a direct answer, in a relaxed and friendly tone.",
            _ => {
                "Direct: the answer in the first sentence, short sentences of one idea, a list of one-line points beyond two of them. No preamble, no recap, nothing he already knows."
            }
        };
        let address = match self.setting(settings::TONE_ADDRESS, channel)?.as_str() {
            settings::INFORMAL => "In French, say \"tu\" to the master.",
            _ => "In French, say \"vous\" to the master.",
        };
        let mut lines = format!("How the master wants you to speak: {style} {address}");
        let instructions = self.setting(settings::INSTRUCTIONS, channel)?;
        if !instructions.is_empty() {
            lines.push_str(&format!("\nStanding instructions of the master:\n{instructions}"));
        }
        Ok(lines)
    }

    pub fn onboarding_step(&self) -> Result<OnboardingStep> {
        Ok(self
            .store()
            .get_value(ONBOARDING_KEY)?
            .and_then(|step| OnboardingStep::parse(&step))
            .unwrap_or(OnboardingStep::Discover))
    }

    pub fn set_onboarding_step(&self, step: OnboardingStep) -> Result<()> {
        self.store().set_value(ONBOARDING_KEY, step.as_str())?;
        self.emit(Event::Onboarding(step));
        if step == OnboardingStep::Done {
            self.sum_up_conversion()?;
        }
        Ok(())
    }

    /// Tells the master once what became of his board, after the welcome.
    fn sum_up_conversion(&self) -> Result<()> {
        if self.store().get_value(CONVERTED_KEY)?.is_none() {
            return Ok(());
        }
        let topics = self.store().list_channels(false)?.len();
        let archived = self.store().list_channels(true)?.len();
        self.post_message(
            &tr!(
                "Votre board est devenu des channels : {topics} ouverts, {archived} archivés. Rien n'a été perdu, et une copie de l'ancien registre est gardée.",
                "Your board has become channels: {topics} open, {archived} archived. Nothing was lost, and a copy of the former registry is kept."
            ),
            None,
            MessageExtras::default(),
        )?;
        self.store().delete_value(CONVERTED_KEY)
    }
}
