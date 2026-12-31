// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The names of the settings and of their values, as the daemon keeps them and the client sends them.

use std::ops::RangeInclusive;

use atlas_i18n::tr;

pub const TONE_STYLE: &str = "tone.style";
pub const TONE_ADDRESS: &str = "tone.address";
pub const INSTRUCTIONS: &str = "instructions";
pub const ALLOW_MERGE: &str = "allow.merge";
pub const ALLOW_WRITE: &str = "allow.write";
pub const ALLOW_INSTALL: &str = "allow.install";
pub const ALLOW_DELETE: &str = "allow.delete";
pub const ALLOW_LAUNCH: &str = "allow.launch";
pub const EXPLORE: &str = "autonomy.explore";
pub const FIXES: &str = "autonomy.fixes";
/// Doing the tasks that need nothing from the master.
pub const POOL: &str = "autonomy.pool";
/// How many of them may wait for his review: what opens no merge request does not count.
pub const TO_REVIEW: &str = "autonomy.toReview";
pub const ADVISED: &str = "autonomy.advised";
pub const RESUME: &str = "autonomy.resume";
pub const APPROVE: &str = "autonomy.approve";
pub const FEEDBACK: &str = "autonomy.feedback";
pub const SESSIONS: &str = "autonomy.sessions";
pub const ISSUES: &str = "sources.issues";
pub const REVIEWS: &str = "sources.reviews";
pub const REVIEWER: &str = "sources.reviewer";
pub const TICKETS: &str = "autonomy.tickets";
pub const MAIN_MODEL: &str = "models.main";
pub const CHANNEL_MODEL: &str = "models.channel";
/// For the few words Atlas writes by itself from facts it already has.
pub const NEWS_MODEL: &str = "models.news";
pub const MERGED_DAYS: &str = "archive.mergedDays";
pub const QUIET_DAYS: &str = "archive.quietDays";
pub const QUOTA_FIVE_HOUR: &str = "quota.fiveHour";
pub const QUOTA_WEEK_START: &str = "quota.weekStart";
pub const QUOTA_WEEK_MAX: &str = "quota.weekMax";
/// What a merge does to a branch, unless the master says otherwise on the merge request.
pub const DELETE_BRANCH: &str = "merge.deleteBranch";
pub const SQUASH: &str = "merge.squash";
pub const NOTIFICATIONS: &str = "notifications";
/// Never, when the master says so, or as long as something runs.
pub const KEEP_AWAKE: &str = "machine.keepAwake";
/// What the master said last, for when `KEEP_AWAKE` is his to say.
pub const KEEP_AWAKE_NOW: &str = "machine.keepAwakeNow";

/// What Atlas does without the master.
pub const FREEDOMS: [&str; 11] = [
    EXPLORE, FIXES, POOL, ADVISED, RESUME, APPROVE, FEEDBACK, REVIEWER, REVIEWS, ISSUES, TICKETS,
];
/// What the master may let Atlas do without asking, the most used first.
pub const PERMISSIONS: [&str; 5] = [ALLOW_MERGE, ALLOW_WRITE, ALLOW_INSTALL, ALLOW_DELETE, ALLOW_LAUNCH];

pub const ON: &str = "on";
pub const OFF: &str = "off";
pub const ASK: &str = "ask";
pub const ALLOW: &str = "allow";
pub const ALL: &str = "all";
pub const NONE: &str = "none";

pub const MANUAL: &str = "manual";
pub const AUTO: &str = "auto";
pub const AWAKE_MODES: [&str; 3] = [OFF, MANUAL, AUTO];

pub const DIRECT: &str = "direct";
pub const DETAILED: &str = "detailed";
pub const WARM: &str = "warm";
pub const STYLES: [&str; 3] = [DIRECT, DETAILED, WARM];
pub const FORMAL: &str = "formal";
pub const INFORMAL: &str = "informal";
pub const ADDRESSES: [&str; 2] = [FORMAL, INFORMAL];

pub const SESSION_BOUNDS: RangeInclusive<u32> = 1..=10;
pub const TO_REVIEW_BOUNDS: RangeInclusive<u32> = 1..=20;
/// In percent of the subscription.
pub const QUOTA_BOUNDS: RangeInclusive<u32> = 10..=100;

/// The name of a setting, as the master reads it.
pub fn label(key: &str) -> String {
    match key {
        TONE_STYLE => tr!("Ton", "Tone"),
        TONE_ADDRESS => tr!("Vous ou tu", "Formal or informal"),
        INSTRUCTIONS => tr!("Consignes", "Instructions"),
        ALLOW_MERGE => tr!("Merger ou déployer", "Merge or deploy"),
        ALLOW_WRITE => tr!("Écrire en votre nom", "Write in your name"),
        ALLOW_INSTALL => tr!("Changer votre système", "Change your system"),
        ALLOW_DELETE => tr!("Supprimer pour de bon", "Delete for good"),
        ALLOW_LAUNCH => tr!("Lancer un gros chantier", "Launch a big piece of work"),
        EXPLORE => tr!("Explorer et proposer des tâches", "Explore and suggest tasks"),
        FIXES => tr!("Lancer les petits fixes", "Launch small fixes"),
        POOL => tr!(
            "Faire seul les tâches qui n'ont pas besoin de vous",
            "Do the tasks that need nothing from you"
        ),
        DELETE_BRANCH => tr!("Supprimer la branche au merge", "Delete the branch on merge"),
        SQUASH => tr!("Squasher les commits au merge", "Squash the commits on merge"),
        ADVISED => tr!("Suivre l'option conseillée", "Follow the advised option"),
        RESUME => tr!("Reprendre quand le quota revient", "Resume when the quota is back"),
        APPROVE => tr!("Approuver les MR à faible risque", "Approve low-risk MRs"),
        FEEDBACK => tr!("Traiter les retours des MR", "Handle the feedback of the MRs"),
        ISSUES => tr!("Suivre les tickets assignés", "Follow the assigned issues"),
        TICKETS => tr!("Faire avancer les tickets", "Move the tickets along"),
        KEEP_AWAKE => tr!("Garder la machine éveillée", "Keep the machine awake"),
        KEEP_AWAKE_NOW => tr!("Machine éveillée en ce moment", "Machine awake right now"),
        REVIEWER => tr!(
            "Relire les MR dont vous êtes reviewer",
            "Review the MRs you are a reviewer of"
        ),
        REVIEWS => tr!(
            "Relire les MR qui vous sont attribuées",
            "Review the MRs assigned to you"
        ),
        SESSIONS => tr!("Sessions autonomes à la fois", "Autonomous sessions at once"),
        TO_REVIEW => tr!("MR autonomes à relire", "Autonomous MRs to review"),
        MAIN_MODEL => tr!("Modèle du fil principal", "Model of the main thread"),
        CHANNEL_MODEL => tr!("Modèle des channels", "Model of the channels"),
        NEWS_MODEL => tr!("Modèle des annonces", "Model of the announcements"),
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
