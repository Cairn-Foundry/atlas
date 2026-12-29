// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings the master changes by asking or with a click: their names, their bounds, the scope
//! that wins, and the ones only his click may widen.

use crate::contract::{
    CardContent, CardKind, ChannelKind, MessageAction, MessageKind, OnboardingStep, SettingInput, SettingScope,
    SettingView, UndoTarget,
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

/// What a setting takes.
enum Values {
    OneOf(&'static [&'static str]),
    Number(u32, u32),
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
        default: "ask",
        values: Values::OneOf(&["ask", "allow"]),
        is_widening: true,
    }
}

const fn freedom(key: &'static str) -> Setting {
    Setting {
        key,
        default: "on",
        values: Values::OneOf(&["off", "on"]),
        is_widening: true,
    }
}

const fn bound(key: &'static str, default: &'static str, least: u32, most: u32) -> Setting {
    Setting {
        key,
        default,
        values: Values::Number(least, most),
        is_widening: true,
    }
}

pub const TONE_STYLE: &str = "tone.style";
pub const TONE_ADDRESS: &str = "tone.address";
pub const INSTRUCTIONS: &str = "instructions";
pub const EXPLORE: &str = "autonomy.explore";
pub const FIXES: &str = "autonomy.fixes";
pub const ADVISED: &str = "autonomy.advised";
pub const RESUME: &str = "autonomy.resume";
pub const APPROVE: &str = "autonomy.approve";
pub const ISSUES: &str = "sources.issues";
pub const REVIEWS: &str = "sources.reviews";
pub const SESSIONS: &str = "autonomy.sessions";
pub const MAIN_MODEL: &str = "models.main";
pub const CHANNEL_MODEL: &str = "models.channel";
pub const MERGED_DAYS: &str = "archive.mergedDays";
pub const QUIET_DAYS: &str = "archive.quietDays";
pub const QUOTA_FIVE_HOUR: &str = "quota.fiveHour";
pub const QUOTA_WEEK_START: &str = "quota.weekStart";
pub const QUOTA_WEEK_MAX: &str = "quota.weekMax";
pub const NOTIFICATIONS: &str = "notifications";

const SETTINGS: [Setting; 24] = [
    setting(TONE_STYLE, "direct", Values::OneOf(&["direct", "detailed", "warm"])),
    setting(TONE_ADDRESS, "formal", Values::OneOf(&["formal", "informal"])),
    setting(INSTRUCTIONS, "", Values::Text(INSTRUCTIONS_MAX_CHARS)),
    permission("allow.merge"),
    permission("allow.write"),
    permission("allow.install"),
    permission("allow.delete"),
    permission("allow.launch"),
    freedom(EXPLORE),
    freedom(FIXES),
    freedom(ADVISED),
    freedom(RESUME),
    // Off, Atlas only notes what it would have approved: the master compares before he turns it on.
    Setting {
        default: "off",
        ..freedom(APPROVE)
    },
    // Off, no text written by others comes in without the master asking for it.
    Setting {
        default: "off",
        ..freedom(ISSUES)
    },
    freedom(REVIEWS),
    bound(SESSIONS, "3", 1, 10),
    setting(MAIN_MODEL, "sonnet", Values::Text(100)),
    setting(CHANNEL_MODEL, "opus", Values::Text(100)),
    setting(MERGED_DAYS, "2", Values::Number(1, 90)),
    setting(QUIET_DAYS, "7", Values::Number(1, 365)),
    bound(QUOTA_FIVE_HOUR, "80", 10, 100),
    bound(QUOTA_WEEK_START, "50", 10, 100),
    bound(QUOTA_WEEK_MAX, "90", 10, 100),
    setting(NOTIFICATIONS, "all", Values::OneOf(&["all", "none"])),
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
        Values::Number(least, most) => value
            .parse::<u32>()
            .is_ok_and(|number| (*least..=*most).contains(&number)),
        Values::Text(most) => value.chars().count() <= *most,
    };
    if is_valid {
        return Ok(value.to_owned());
    }
    let expected = match &setting.values {
        Values::OneOf(names) => names.join(", "),
        Values::Number(least, most) => tr!("de {least} à {most}", "from {least} to {most}"),
        Values::Text(most) => tr!("{most} caractères au plus", "{most} characters at most"),
    };
    refuse!(
        "{} : valeur refusée ({value}), attendu : {expected}",
        "{}: value refused ({value}), expected: {expected}",
        setting.key
    )
}

/// The name of a setting, as the master reads it.
fn label(key: &str) -> String {
    match key {
        TONE_STYLE => tr!("Ton", "Tone"),
        TONE_ADDRESS => tr!("Vous ou tu", "Formal or informal"),
        INSTRUCTIONS => tr!("Consignes", "Instructions"),
        "allow.merge" => tr!("Merger ou déployer", "Merge or deploy"),
        "allow.write" => tr!("Écrire en votre nom", "Write in your name"),
        "allow.install" => tr!("Changer votre système", "Change your system"),
        "allow.delete" => tr!("Supprimer pour de bon", "Delete for good"),
        "allow.launch" => tr!("Lancer un gros chantier", "Launch a big piece of work"),
        EXPLORE => tr!("Explorer et proposer des tâches", "Explore and suggest tasks"),
        FIXES => tr!("Lancer les petits fixes", "Launch small fixes"),
        ADVISED => tr!("Suivre l'option conseillée", "Follow the advised option"),
        RESUME => tr!("Reprendre quand le quota revient", "Resume when the quota is back"),
        APPROVE => tr!("Approuver les MR à faible risque", "Approve low-risk MRs"),
        ISSUES => tr!("Suivre les tickets assignés", "Follow the assigned issues"),
        REVIEWS => tr!("Relire les MR attribuées", "Review the assigned MRs"),
        SESSIONS => tr!("Sessions autonomes à la fois", "Autonomous sessions at once"),
        MAIN_MODEL => tr!("Modèle du fil principal", "Model of the main thread"),
        CHANNEL_MODEL => tr!("Modèle des channels", "Model of the channels"),
        MERGED_DAYS => tr!("Archivage après un merge, en jours", "Archiving after a merge, in days"),
        QUIET_DAYS => tr!(
            "Archivage sans activité, en jours",
            "Archiving without activity, in days"
        ),
        QUOTA_FIVE_HOUR => tr!("Plafond sur 5 heures, en %", "Limit over 5 hours, in %"),
        QUOTA_WEEK_START => tr!("Plafond de début de semaine, en %", "Limit early in the week, in %"),
        QUOTA_WEEK_MAX => tr!("Plafond de fin de semaine, en %", "Limit late in the week, in %"),
        _ => tr!("Notifications", "Notifications"),
    }
}

fn value_label(value: Option<&str>) -> String {
    match value {
        None => tr!("par défaut", "default"),
        Some("ask") => tr!("demander", "ask"),
        Some("allow") => tr!("sans demander", "without asking"),
        Some("on" | "all") => tr!("activé", "on"),
        Some("off" | "none") => tr!("coupé", "off"),
        Some("direct") => tr!("direct", "direct"),
        Some("detailed") => tr!("détaillé", "detailed"),
        Some("warm") => tr!("chaleureux", "warm"),
        Some("formal") => tr!("vous", "formal"),
        Some("informal") => tr!("tu", "informal"),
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
        if setting.key == MAIN_MODEL {
            return self.0.deps.config.orchestrator_model.clone();
        }
        setting.default.to_owned()
    }

    /// The value that holds for a channel, or everywhere without one: the most precise scope wins.
    pub fn setting(&self, key: &str, channel: Option<&ChannelRecord>) -> Result<String> {
        let setting = find(key)?;
        let mut scopes = Vec::new();
        if let Some(channel) = channel {
            scopes.push(format!("{CHANNEL_PREFIX}{}", channel.id));
            scopes.extend(channel.repo_path.iter().map(|path| format!("{PROJECT_PREFIX}{path}")));
        }
        scopes.push(EVERYWHERE.to_owned());
        for scope in scopes {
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

    /// The value that holds for the work of an agent, in its own project when it has no channel.
    pub fn agent_setting(&self, key: &str, agent: &AgentRecord) -> Result<String> {
        let channel = match &agent.channel {
            Some(channel) => self.store().get_channel(&channel.id)?,
            None => None,
        };
        self.setting(key, channel.as_ref())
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
            None if scope != EVERYWHERE => return Ok(!matches!(value, None | Some("ask" | "off"))),
            None => default.clone(),
        };
        let after = value.unwrap_or(&default);
        Ok(match &setting.values {
            Values::Number(..) => after.parse::<u32>().unwrap_or(0) > before.parse::<u32>().unwrap_or(0),
            _ => matches!(after, "allow" | "on") && after != before,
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
            kind: Some(MessageKind::Notice),
            actions: vec![MessageAction::Undo {
                target: UndoTarget::Setting { change_id: change.id },
                is_undone: false,
            }],
            channel_id: thread.map(str::to_owned),
            ..MessageExtras::default()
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
        let style = match self.setting(TONE_STYLE, channel)?.as_str() {
            "detailed" => "Give the reasons and what was checked, still without filler.",
            "warm" => "Same content as a direct answer, in a relaxed and friendly tone.",
            _ => "Direct: the essential, in one or two sentences.",
        };
        let address = match self.setting(TONE_ADDRESS, channel)?.as_str() {
            "informal" => "In French, say \"tu\" to the master.",
            _ => "In French, say \"vous\" to the master.",
        };
        let mut lines = format!("How the master wants you to speak: {style} {address}");
        let instructions = self.setting(INSTRUCTIONS, channel)?;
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
        let open = self.store().list_channels(false)?;
        let topics = open.iter().filter(|channel| channel.kind == ChannelKind::Topic).count();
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
