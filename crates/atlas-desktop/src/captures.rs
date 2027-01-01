// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Draws the window without opening one, on an invented factory, to check it by eye.
//!
//! `ATLAS_CAPTURES=<folder> cargo test -p atlas-desktop captures -- --ignored`

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use atlas_link::settings;
use chrono::{SecondsFormat, TimeDelta, Utc};
use gpui_kit::{
    App, AppContext as _, HeadlessAppContext, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, ScrollDelta, ScrollEvent, Window, point, px, size,
};
use serde_json::{Value, json};

use crate::factory::tests::{agent_json, event};
use crate::factory::{Factory, ThreadKey};
use crate::model::{FindingsState, PipelineState, ReviewProgress, ToolView, TriageView};
use crate::preferences::Preferences;
use crate::settings::Tab;
use crate::shell::Shell;
use crate::store::{ReadDelivery, ReadJobs, ReadThreads, ReadTriage, Section, Store};
use crate::{terminal, theme};

const WIDTH: f32 = 1440.0;
const HEIGHT: f32 = 900.0;

fn ago(minutes: i64) -> String {
    (Utc::now() - TimeDelta::minutes(minutes)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn channel(id: &str, title: &str, project: &str, state: &str, detail: Option<&str>, minutes: i64) -> Value {
    json!({ "id": id, "title": title, "isNaming": title.is_empty(), "project": project,
        "ticketRef": (id == "export").then_some("SHOP-12"),
        "summary": (id == "export").then_some("Exporter les commandes en CSV, avec les filtres affichés à l'écran."),
        "origin": null, "state": state,
        "stateDetail": detail, "waitingCount": u8::from(matches!(state, "question" | "plan")),
        "agentCount": u8::from(state != "quiet"), "activeAt": ago(minutes), "archivedAt": null })
}

fn message(id: &str, role: &str, text: &str, channel: Option<&str>, card: Option<&str>, minutes: i64) -> Value {
    json!({ "id": id, "role": role, "kind": if card.is_some() { "card" } else { "text" }, "text": text, "card": null,
        "actions": [], "agentId": null, "channelId": channel, "cardId": card, "suggestions": [],
        "createdAt": ago(minutes) })
}

/// A message another conversation of Atlas wrote.
fn sent_by(mut message: Value, sender: Value) -> Value {
    message["sender"] = sender;
    message
}

fn notice(id: &str, text: &str, topic: &str, minutes: i64) -> Value {
    let mut notice = message(id, "assistant", text, Some("export"), None, minutes);
    notice["kind"] = json!("notice");
    notice["topic"] = json!(topic);
    notice
}

const DELIVERY_URL: &str = "https://example.com/shop/pull/";

fn delivery(title: &str, channel: Option<&str>, kind: &str, risk: Option<&str>, blocker: Option<&str>) -> Value {
    json!({ "agentId": "a", "url": format!("{DELIVERY_URL}{title}"), "headSha": "abc", "title": title,
        "project": "example/shop", "channelId": channel, "state": "open", "pipeline": "success", "kind": kind,
        "risk": risk, "reasons": if risk == Some("high") { json!(["touche aux données"]) } else { json!([]) },
        "added": 4, "removed": 1, "blocker": blocker, "isEnvironmentOpen": true, "targetBranch": "main",
        "hasConflicts": blocker.is_some_and(|blocker| blocker.contains("conflit")),
        "hasFeedback": blocker.is_some_and(|blocker| blocker.contains("commentaire")),
        "isApprovedOnForge": false, "approval": (blocker.is_none() && risk == Some("very-low")).then_some("suggested"), "assigned": null,
        "findingsState": "current", "mergeOptions": { "deletesBranch": true, "squashes": false },
        "approvers": [] })
}

/// A merge request of someone else, given to the user.
fn assigned(title: &str, risk: Option<&str>, review: &str, blocker: Option<&str>) -> Value {
    let mut given = delivery(title, Some("export"), "feature", risk, blocker);
    given["assigned"] = json!({ "author": "jane", "review": review, "verdict": null, "isPublished": false });
    given["approval"] = Value::Null;
    given
}

fn in_project(mut delivery: Value, project: &str) -> Value {
    delivery["project"] = project.into();
    delivery
}

/// Any picture of the repository stands for one of an agent.
fn picture(name: &str) -> String {
    format!("{}/../../.github/images/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn read_delivery() -> ReadDelivery {
    let detail = json!({
        "sections": [
            { "title": "Ce qui change", "isMain": true,
              "text": "La liste des factures s'exporte en CSV, avec les filtres affichés à l'écran." },
            { "title": "Critères vérifiés", "isMain": false, "text": "- Le fichier suit les filtres." },
            { "title": "Depuis la review précédente", "isMain": false, "text": "Le nom du fichier est corrigé." },
        ],
        "findings": [
            { "severity": "high", "category": "Data Integrity", "path": "src/invoices/invoice-list.tsx", "line": 14,
              "title": "Un filtre vide exporte tout le catalogue",
              "text": "Sans filtre, `exportRows` reçoit `undefined` et lit les factures de tous les clients." },
            { "severity": "nitpick", "category": "Maintainability", "path": "src/invoices/export.ts", "line": null,
              "title": "Le séparateur est écrit deux fois", "text": "" },
        ],
        "riskNote": "Le changement est isolé et facile à annuler.",
        "captures": [{ "screen": "Liste des factures",
            "before": { "caption": "Aucun moyen d'exporter", "path": picture("banner-light.png") },
            "after": { "caption": "Un bouton exporte la liste", "path": picture("story-light.png") } }],
        "environment": { "type": "local" },
        "files": [
            { "path": "src/invoices/invoice-list.tsx", "previousPath": null, "added": 2, "removed": 1, "isTest": false,
              "status": "changed",
              "patch": "@@ -12,3 +12,4 @@ export function InvoiceList() {\n   <Toolbar>\n-    <Filters value={filters} />\n+    <Filters value={filters} onChange={setFilters} />\n+    <ExportButton filters={filters} />\n   </Toolbar>" },
            { "path": "src/invoices/export.ts", "previousPath": null, "added": 5, "removed": 0, "isTest": false,
              "status": "added",
              "patch": "@@ -0,0 +1,5 @@\n+// One line per invoice.\n+export async function exportRows(filters: Filters): Promise<string> {\n+  const rows = await fetchInvoices(filters, { limit: 5000 });\n+  return rows.map((row) => row.join(';')).join('\\n');\n+}" },
            { "path": "tests/export.test.ts", "previousPath": null, "added": 2, "removed": 0, "isTest": true,
              "status": "added",
              "patch": "@@ -0,0 +1,2 @@\n+it('exports the filtered list', () => {\n+});" },
            { "path": "src/legacy/print.ts", "previousPath": null, "added": 0, "removed": 900, "isTest": false,
              "status": "removed",
              "patch": format!("@@ -1,900 +0,0 @@\n{}", "-console.log('one more line of the old printer');\n".repeat(900)) },
            { "path": "src/legacy/readme.md", "previousPath": null, "added": 1, "removed": 1, "isTest": false,
              "status": "changed", "patch": "@@ -1 +1 @@\n-The old printer.\n+The printer is gone." },
        ],
    });
    ReadDelivery {
        url: format!("{DELIVERY_URL}feat: exporter la liste des factures"),
        head_sha: Some("abc".to_owned()),
        review: Some(ReviewProgress::UpToDate),
        findings_state: FindingsState::Current,
        pipeline: PipelineState::Success,
        detail: Some(Ok(Arc::new(serde_json::from_value(detail).expect("a delivery")))),
    }
}

fn read_triage() -> TriageView {
    let triage = json!({ "author": "jane",
        "people": [{ "login": "jane", "name": "Jane Doe" }, { "login": "sam", "name": "Sam Roe" },
            { "login": "robin", "name": null }],
        "labels": [{ "name": "bug", "color": "d73a4a" }, { "name": "export", "color": "0e8a16" }],
        "assignees": ["jane"], "reviewers": ["sam", "robin"], "chosenLabels": ["export"],
        "branches": ["main", "develop", "release"], "target": "main", "viewer": "sam" });
    serde_json::from_value(triage).expect("a triage")
}

/// What people wrote on the forge: on a line, then about the whole merge request.
fn read_threads(delivery: &ReadDelivery) -> ReadThreads {
    let comment = |author: &str, is_viewer: bool, text: &str, minutes: i64| json!({ "author": author, "isViewer": is_viewer, "text": text, "createdAt": ago(minutes) });
    let threads = json!([
        { "id": "t1", "url": "https://example.com/shop/pull/1#t1", "path": "src/invoices/invoice-list.tsx", "line": 14,
          "comments": [
            comment("robin", false, "Il faudrait désactiver le bouton quand la liste est vide.", 90),
            comment("sam", true, "Oui, je m'en occupe.", 40),
          ] },
        { "id": "t2", "url": "https://example.com/shop/pull/1#t2", "path": null, "line": null,
          "comments": [comment("robin", false, "Peut-on **documenter** le format du fichier ?", 60)] },
    ]);
    let threads = serde_json::from_value(threads).expect("threads");
    ReadThreads::showing(delivery.url.clone(), threads)
}

fn read_jobs(delivery: &ReadDelivery) -> ReadJobs {
    let job = |stage: &str, name: &str, state: &str, is_optional: bool| {
        json!({ "name": name, "stage": stage, "state": state, "isOptional": is_optional,
            "url": "https://example.com/jobs/1", "startedAt": (state != "pending").then(|| ago(6)),
            "endedAt": matches!(state, "success" | "failed").then(|| ago(2)) })
    };
    let jobs = json!([
        job("lint", "eslint", "success", false),
        job("lint", "audit", "failed", true),
        job("test", "unit", "success", false),
        job("test", "e2e", "running", false),
        job("deploy", "review-app", "pending", false),
    ]);
    ReadJobs::showing(delivery, serde_json::from_value(jobs).expect("jobs"))
}

fn card(id: &str, channel: Option<&str>, kind: &str, content: Value) -> Value {
    let mut full = json!({ "title": "", "body": null, "options": [], "advice": null, "sections": [],
        "suggestions": [], "command": null, "mergeRequests": [], "launchId": null, "language": null });
    for (key, value) in content.as_object().expect("an object") {
        full[key] = value.clone();
    }
    json!({ "id": id, "channelId": channel, "agentId": null, "kind": kind, "state": "open", "content": full,
        "answer": null, "createdAt": ago(60), "updatedAt": ago(60) })
}

fn step(name: &str, state: &str) -> Value {
    json!({ "id": name, "brickId": name, "name": name, "state": state, "pass": 1, "model": "opus", "effort": "high",
        "startedAt": ago(40), "endedAt": (state == "done").then(|| ago(20)), "waitMs": 0, "usage": null,
        "toolCalls": 12, "findings": null, "delivered": [] })
}

fn task(id: &str, state: &str, author: &str, title: &str, channel: Option<&str>) -> Value {
    json!({ "id": id, "title": title, "state": state, "project": "shop", "channelId": channel,
        "summary": "Quand la banque refuse une carte, la page revient au panier sans un mot.",
        "sections": [{ "name": "Pourquoi le faire", "text": "Des clients prêts à payer sont bloqués." },
            { "name": "Ce dont je ne suis pas sûr", "text": "Toutes les banques ne donnent pas la raison." }],
        "origins": [{ "author": author, "label": (author == "external").then_some("Jira, SHOP-14"), "url": null }],
        "reason": null, "conditions": [], "priority": "normal",
        "priorityReason": "Le support reçoit la même question chaque jour.",
        "comments": [{ "id": "c1", "role": "assistant", "text": "Faut-il aussi un e-mail ?", "createdAt": ago(30) }],
        "kind": "fix", "rank": 0, "isSorted": true, "isOutdated": false,
        "isAnswering": state == "yours", "createdAt": ago(300), "updatedAt": ago(30) })
}

fn with(mut value: Value, changes: Value) -> Value {
    for (key, change) in changes.as_object().expect("changes") {
        value[key] = change.clone();
    }
    value
}

fn habit(id: &str, state: &str, text: &str, when: &str) -> Value {
    json!({ "id": id, "state": state, "text": text, "when": (!when.is_empty()).then_some(when), "action": null,
        "exception": null, "project": null, "nextAt": null,
        "problem": (state == "unclear").then_some("Que faut-il surveiller, et à partir de quand est-ce grave ?") })
}

fn day_point(kind: &str, state: &str, time: &str, text: &str, detail: &str) -> Value {
    with(
        habit(kind, state, text, ""),
        json!({ "action": detail, "point": { "kind": kind, "time": time, "days": [1, 2, 3, 4, 5] } }),
    )
}

fn settings() -> Value {
    let values = [
        (settings::TONE_STYLE, "direct"),
        (settings::TONE_ADDRESS, "formal"),
        ("instructions", ""),
        (settings::ALLOW_MERGE, "ask"),
        (settings::ALLOW_WRITE, "ask"),
        (settings::ALLOW_INSTALL, "ask"),
        (settings::ALLOW_DELETE, "ask"),
        (settings::ALLOW_LAUNCH, "ask"),
        (settings::EXPLORE, "on"),
        (settings::FIXES, "on"),
        (settings::POOL, "on"),
        (settings::DELETE_BRANCH, "on"),
        (settings::SQUASH, "off"),
        (settings::ADVISED, "on"),
        (settings::RESUME, "on"),
        (settings::FEEDBACK, "on"),
        (settings::SESSIONS, "3"),
        (settings::TO_REVIEW, "3"),
        (settings::REVIEWER, "on"),
        (settings::REVIEWS, "on"),
        (settings::ISSUES, "on"),
        (settings::TICKETS, "on"),
        ("notifications", "all"),
        (settings::MAIN_MODEL, "sonnet"),
        (settings::CHANNEL_MODEL, "opus"),
        (settings::NEWS_MODEL, "haiku"),
        (settings::KEEP_AWAKE, settings::MANUAL),
        (settings::KEEP_AWAKE_NOW, "on"),
    ];
    values
        .iter()
        .map(|(key, value)| json!({ "key": key, "value": value, "scope": { "type": "everywhere" } }))
        .collect()
}

fn brick(id: &str, name: &str, description: &str, is_disabled: bool) -> Value {
    json!({ "id": id, "name": name, "description": description, "effort": null, "cacheTtl": "5m",
        "isDisabled": is_disabled, "isWatch": false, "maxPasses": null, "fixedBy": [] })
}

fn factory(onboarding: &str) -> Factory {
    let export = json!({ "id": "export", "title": "Export des commandes" });
    let steps = [
        step("Explorer", "done"),
        step("Planifier", "done"),
        step("Coder", "current"),
        step("Relire", "upcoming"),
        step("Livrer", "upcoming"),
    ];
    let mut routed = message("m4", "assistant", "Transmis à Export des commandes.", None, None, 12);
    routed["kind"] = json!("notice");
    routed["actions"] = json!([{ "type": "channel", "channelId": "export" }, { "type": "undo", "target": { "kind": "route", "messageId": "m4b" }, "isUndone": false }]);
    let mut ended = message(
        "m5",
        "assistant",
        "**Guide de démarrage** est terminé, le rapport est à lire.\n\
         - **Choix** : pas de cache, il aurait masqué le problème.\n\
         - **Noté** : le compteur relit toute la table.",
        None,
        None,
        6,
    );
    ended["actions"] = json!([{ "type": "channel", "channelId": "guide" }]);
    let mut launched = message(
        "m6",
        "assistant",
        "Lancé dans le channel \u{ab} Échecs de paiement \u{bb} : je cherche pourquoi la reprise ne s'arrête pas.",
        None,
        None,
        5,
    );
    launched["actions"] = json!([{ "type": "channel", "channelId": "payment" }]);
    let plan = json!({ "title": "Export en CSV", "body": "Exporter ce que la liste montre.",
        "sections": [{ "name": "steps", "text": "- **Le fichier** : une ligne par commande.\n- **Le bouton** : au-dessus de la liste." }] });
    let mut settled = card("settled", Some("export"), "plan", plan);
    settled["state"] = json!("answered");
    settled["answer"] = json!("Validé");
    let mut scripted = habit(
        "h0",
        "on",
        "Préviens-moi des MR à relire, entre 10 h et 16 h 30.",
        "Toutes les 15 min de 10 h à 16 h 30, en semaine",
    );
    scripted["script"] = json!(
        "import atlas\n\nfor mr in atlas.merge_requests():\n    if mr[\"needs_review\"]:\n        atlas.tell(mr[\"title\"])"
    );
    scripted["lastRunAt"] = json!(ago(9));
    let mut factory = Factory::default();
    factory.apply(event(json!({ "type": "snapshot", "snapshot": {
        "language": "fr", "bricks": [
            brick("plan", "Plan", "Écrit le plan que le code va suivre.", false),
            brick("tests", "Tests", "Lance toute la suite et vérifie que les tests protègent le code modifié.", true),
        ],
        "projects": [{ "name": "shop", "path": "/repos/shop" }, { "name": "docs", "path": "/repos/docs" }],
        "agents": [
            agent_json("a", json!({ "title": "Export CSV des commandes", "channel": export, "steps": steps,
                "stepStartedAt": ago(20), "branch": "feat/SHOP-12/export", "ticketRef": "SHOP-12",
                "summary": { "tokens": null, "activeMs": 2_400_000, "waitMs": 60_000, "toolCalls": 24,
                    "doneStepCount": 2, "stepCount": 5, "loopPassCount": 0 } })),
            agent_json("over", json!({ "title": "Filtres de la liste des commandes", "channel": export,
                "status": "done","branch": "feat/SHOP-11/filters", "ticketRef": "SHOP-11",
                "steps": [step("Coder", "done"), step("Relire", "done"), step("Livrer", "done")],
                "report": { "stepName": "Livrer", "writtenAt": ago(50),
                    "markdown": "## Ce qui a été fait\n\nLa liste se filtre par date et par client.\n\n- Les filtres restent dans l'adresse de la page.\n- Une recherche vide montre tout." },
                "mergeRequests": [{ "url": "https://example.com/shop/pull/11", "forge": "github",
                    "project": "example/shop", "number": 11, "title": "feat: filtrer la liste des commandes",
                    "state": "merged", "pipeline": "success", "pendingThreads": 0, "answeredThreads": 2,
                    "checkedAt": ago(5), "readError": null }] })),
        ],
        "channels": [
            channel("export", "Export des commandes", "shop", "working", Some("Coder"), 3),
            channel("payment", "Échecs de paiement", "shop", "question", None, 12),
            channel("migration", "Migration de la base", "shop", "plan", None, 50),
            channel("guide", "Guide de démarrage", "docs", "merged", None, 60 * 20),
            channel("naming", "", "shop", "quiet", None, 0),
        ],
        "archivedChannelCount": 4,
        "messages": [
            message("m1", "assistant", "Bonjour. Deux sujets vous attendent, le reste avance sans vous.", None, None, 95),
            message("m2", "user", "Où en est l'export des commandes ?", None, None, 14),
            message("m3", "assistant", "Il est en cours de code : le format CSV est prêt, il reste **le filtre par date**. La relecture suivra, sans action de votre part.", None, None, 13),
            message("m4b", "user", "Ajoute aussi le numéro de client dans le fichier", None, None, 12),
            routed,
            ended,
            launched,
        ],
        "cards": [
            card("question", Some("payment"), "question", json!({ "title": "Que faire d'un paiement refusé deux fois ?",
                "body": "Le code actuel réessaie sans fin.",
                "options": [
                    { "label": "Arrêter et prévenir le client", "detail": "Un e-mail part, la commande reste en attente.", "isAdvised": true },
                    { "label": "Réessayer le lendemain", "detail": null, "isAdvised": false },
                ],
                "advice": "Le client sait quoi faire, et rien ne se perd.",
                "suggestions": ["Pourquoi pas les deux ?"] })),
            card("plan", Some("migration"), "plan", json!({ "title": "Migration de la base en deux temps",
                "body": "Changer de base sans perdre une commande.",
                "sections": [{ "name": "steps", "text": "- **Copier les tables** : la boutique reste ouverte pendant la copie.\n- **Comparer les deux bases** : le nombre de lignes, puis les totaux.\n- **Basculer** : une minute de lecture seule." },
                    { "name": "choices", "text": "- Quand basculer ? -> La nuit, quand personne ne commande.\n- Garder l'ancienne base ? -> Oui, une semaine." }],
                "suggestions": ["C'est trop risqué"] })),
            settled,
            card("content", Some("guide"), "content", json!({ "title": "Mail au client", "language": null,
                "body": "Bonjour,\n\nVotre commande est prête. Vous pouvez venir la chercher dès demain, de 9 h à 18 h.\n\nBonne journée,\nLa boutique" })),
            card("code", Some("guide"), "content", json!({ "title": "Script de sauvegarde", "language": "sh",
                "body": "#!/bin/sh\nset -eu\npg_dump shop > \"backup-$(date +%F).sql\"" })),
            card("audit", Some("guide"), "report", json!({ "title": "Pourquoi la recherche est lente",
                "body": "La recherche tient aujourd'hui, mais ralentira dès que le catalogue doublera. Deux index suffisent.",
                "board": { "level": "watch",
                    "figures": [
                        { "value": "1,8 s", "label": "pour afficher la liste", "level": "problem" },
                        { "value": "3", "label": "requêtes à reprendre", "level": "watch" },
                        { "value": "0", "label": "donnée à changer", "level": "good" },
                    ],
                    "topics": [
                        { "title": "Le tri lit toute la table", "level": "problem",
                          "text": "Chaque page affichée relit tous les produits.", "action": "Ajouter un index sur le nom" },
                        { "title": "Le filtre par catégorie", "level": "watch",
                          "text": "Rapide pour l'instant, lent au-delà de 50 000 produits.", "action": "Ajouter un index sur la catégorie" },
                        { "title": "Les fiches produit", "level": "good",
                          "text": "Elles s'ouvrent en 0,1 s, rien à faire.", "action": null },
                    ],
                    "text": "Trois requêtes prennent 90 % du temps." },
                "options": [
                    { "label": "Ajouter les deux index", "detail": "Une petite MR, sans coupure.", "isAdvised": true },
                    { "label": "Revoir aussi le compteur", "detail": "Plus long, et le gain est faible.", "isAdvised": false },
                ],
                "advice": "Elle règle ce qui se voit, et le reste peut attendre." })),
        ],
        "tasks": [
            with(
                task("t1", "yours", "external", "Dire au client pourquoi son paiement est refusé", None),
                json!({ "missing": "Faut-il montrer la raison donnée par la banque, ou un message général ?" }),
            ),
            task("t2", "running", "user", "Filtrer l'export par date", Some("export")),
            task("t3", "running", "orchestrator", "Limiter les reprises de paiement", Some("payment")),
            task("t4", "yours", "agent", "Accélérer la recherche produits", None),
            with(
                task("t5", "waiting", "user", "Compte rendu de réunion", None),
                json!({ "conditions": [{ "type": "check", "about": "le compte rendu de la réunion", "script": "" }] }),
            ),
            task("t8", "planned", "agent", "Nommer les colonnes de l'export", None),
            with(
                task("t9", "planned", "orchestrator", "Auditer les droits d'accès", None),
                json!({ "rank": 1, "kind": "report" }),
            ),
            with(
                task("t10", "planned", "agent", "Un libellé coupé sur mobile", None),
                json!({ "rank": u32::MAX, "isSorted": false }),
            ),
            with(
                task("t11", "yours", "agent", "Corriger l'ancien écran d'export", None),
                json!({ "isOutdated": true, "reason": "L'écran a été retiré la semaine dernière." }),
            ),
            task("t6", "done", "user", "Recherche produits", None),
            task("t7", "dropped", "agent", "Changer de police", None),
        ],
        "habits": [
            day_point("morning", "on", "09:00", "Point du matin",
                "Ce qui a bougé depuis la veille, par quoi commencer et ce que je prends aujourd'hui"),
            day_point("afternoon", "off", "14:00", "Point de l'après-midi",
                "Ce qui a changé depuis le matin, ce qui bloque et la suite de la journée"),
            day_point("evening", "on", "18:00", "Point du soir",
                "Ce qui est fait, ce qu'il vous reste à relire et ce que je fais en votre absence"),
            scripted,
            habit("h1", "on", "Le matin, dis-moi par quoi commencer.", "Chaque jour à 9 h"),
            habit("h2", "on", "Quand une pipeline échoue, cherche la cause.", "Dès qu'une pipeline échoue"),
            habit("h3", "off", "Le vendredi, résume ce qui a été livré.", "Vendredi à 17 h, s'il y a eu un merge"),
            habit("h4", "reading", "Le premier du mois, regarde les dépendances.", ""),
            habit("h5", "unclear", "Préviens-moi si ça chauffe.", ""),
        ],
        "approvalRecord": { "agreed": 11, "disagreed": 1 },
        "deliveries": [
            with(
                assigned("feat: exporter la liste des factures", Some("low"), "up-to-date", None),
                json!({ "approvers": [{ "login": "robin", "isViewer": false, "isOnHead": true },
                        { "login": "alex", "isViewer": false, "isOnHead": false }],
                    "discussion": { "channelId": "talk", "answeredAt": ago(3) } }),
            ),
            with(
                delivery("fix: un libellé coupé", None, "fix", Some("low"), Some("attend un retour")),
                json!({ "awaiting": "waiting" }),
            ),
            assigned("fix: arrondi de la TVA", None, "under-way", Some("review en cours")),
            delivery("feat: un bouton pour exporter les factures", Some("export"), "feature", Some("very-low"), None),
            delivery("fix: un accent mal affiché", None, "fix", Some("very-low"), None),
            in_project(
                delivery("docs: une étape manquait", None, "docs", Some("very-low"), Some("pipeline en cours")),
                "example/api",
            ),
            delivery(
                "test: cas de la carte expirée",
                None,
                "tests",
                Some("low"),
                Some("un commentaire sans réponse"),
            ),
            delivery("feat: adresse de livraison", None, "feature", Some("high"), Some("en conflit avec main")),
        ],
        "quota": {
            "fiveHour": { "usedPercent": 42, "limitPercent": 80, "resetsAt": (Utc::now() + TimeDelta::hours(2)).to_rfc3339() },
            "week": { "usedPercent": 31, "limitPercent": 50, "resetsAt": (Utc::now() + TimeDelta::days(4)).to_rfc3339() },
        },
        "activities": [], "onboarding": onboarding, "settings": settings(), "isKeepingAwake": true
    }})));
    let of_agent = |id: &str, kind: &str, text: &str, card: Value, minutes: i64| {
        let mut message = message(id, "assistant", text, None, None, minutes);
        message["kind"] = json!(kind);
        message["agentId"] = json!("a");
        message["card"] = card;
        message
    };
    let report = "## Ce qui ralentit la recherche\n\nTrois requêtes prennent 90 % du temps, toutes sur la table des \
        produits.\n\n- Le tri par nom lit la table entière.\n- Le filtre par catégorie n'a pas d'index.\n- Le \
        compteur relit toutes les lignes à chaque page.\n\n## Ce que je propose\n\nAjouter deux index, puis garder \
        le compteur en mémoire pendant une minute. Aucune donnée ne change.\n\n| Page | Avant | Après |\n| --- | --- \
        | --- |\n| Liste | 1,8 s | 0,2 s |\n| Fiche | 0,4 s | 0,1 s |\n\nLe détail des mesures est dans le dossier \
        de l'agent.";
    let threads = [
        (
            "naming",
            vec![message(
                "n1",
                "user",
                "Regarde pourquoi la page des stocks se vide le soir",
                Some("naming"),
                None,
                0,
            )],
        ),
        (
            "guide",
            vec![
                message(
                    "r1",
                    "user",
                    "Pourquoi la recherche est-elle lente ?",
                    Some("guide"),
                    None,
                    50,
                ),
                of_agent(
                    "r2",
                    "launch",
                    "Lancé avec le parcours par défaut.",
                    json!({ "ticketRef": null, "steps": [], "mergeRequests": [] }),
                    49,
                ),
                of_agent(
                    "r3",
                    "delivered",
                    "",
                    json!({ "ticketRef": null, "steps": [], "mergeRequests": [], "report": report }),
                    20,
                ),
                of_agent(
                    "r4",
                    "delivered",
                    "",
                    json!({ "ticketRef": null, "steps": [], "mergeRequests": [
                        "https://example.com/shop/pull/feat: un bouton pour exporter les factures",
                        "https://example.com/shop/pull/11",
                    ] }),
                    10,
                ),
                message("r5", "assistant", "", Some("guide"), Some("content"), 8),
                message("r6", "assistant", "", Some("guide"), Some("code"), 7),
                message("r7", "assistant", "", Some("guide"), Some("audit"), 6),
            ],
        ),
        (
            "payment",
            vec![
                message(
                    "p1",
                    "user",
                    "Regarde pourquoi des paiements échouent en boucle",
                    Some("payment"),
                    None,
                    30,
                ),
                message(
                    "p2",
                    "assistant",
                    "Trouvé : la reprise n'a pas de limite.",
                    Some("payment"),
                    None,
                    14,
                ),
                message("p3", "assistant", "", Some("payment"), Some("question"), 12),
            ],
        ),
        (
            "migration",
            vec![message("g1", "assistant", "", Some("migration"), Some("plan"), 50)],
        ),
        (
            "export",
            vec![
                message(
                    "e1",
                    "user",
                    "Il me faut un export CSV des commandes",
                    Some("export"),
                    None,
                    45,
                ),
                message(
                    "e2",
                    "assistant",
                    "C'est parti. Je code sur `feat/SHOP-12/export`.",
                    Some("export"),
                    None,
                    41,
                ),
                message("e3", "assistant", "", Some("export"), Some("settled"), 38),
                notice("e4", "Ticket SHOP-12 passé en cours.", "ticket", 36),
                sent_by(
                    message(
                        "e5",
                        "user",
                        "Le point-virgule est refusé par le tableur du client : prévois aussi la virgule.",
                        Some("export"),
                        None,
                        30,
                    ),
                    json!({ "kind": "channel", "title": "Échecs de paiement" }),
                ),
                notice("e6", "Relecture de la MR demandée.", "review", 28),
                notice("e7", "MR mergée dans main.", "merge", 27),
            ],
        ),
        (
            "talk",
            vec![
                message(
                    "k1",
                    "user",
                    "Pourquoi une limite à 5000 lignes ?",
                    Some("talk"),
                    None,
                    4,
                ),
                message(
                    "k2",
                    "assistant",
                    "Pour que l'export tienne en mémoire. Au-delà, le fichier serait coupé sans que l'écran le dise : c'est le seul point que je relèverais.",
                    Some("talk"),
                    None,
                    3,
                ),
            ],
        ),
    ];
    for (id, messages) in threads {
        let page = json!({ "messages": messages, "cards": [], "agents": [], "launches": [], "hasMore": false,
            "decisions": if id == "export" { json!([{ "id": "d1", "author": "agent", "subject": "Séparateur",
                "choice": "point-virgule", "reason": "Celui des tableurs en français.", "correction": null,
                "channelId": id, "agentId": null, "createdAt": ago(35) }]) }
                else { json!([]) } });
        let page = serde_json::from_value(page).expect("a page");
        factory.read_thread(&Some(id.to_owned()), page, false);
    }
    factory
}

struct Scene {
    name: &'static str,
    onboarding: &'static str,
    section: Section,
    thread: Option<&'static str>,
    /// What the pointer does before the picture is taken, one frame after the other.
    gestures: [Option<Gesture>; 2],
}

#[derive(Clone, Copy)]
enum Gesture {
    /// Down what is under the pointer, by that much.
    Scroll((f32, f32), f32),
    Click(MouseButton, f32, f32),
    Key(&'static str),
    /// From one point to another, the button held.
    Drag((f32, f32), (f32, f32)),
}

const fn scene(name: &'static str, onboarding: &'static str, section: Section, thread: Option<&'static str>) -> Scene {
    Scene {
        name,
        onboarding,
        section,
        thread,
        gestures: [None, None],
    }
}

const fn after(scene: Scene, gesture: Gesture) -> Scene {
    let gestures = match scene.gestures {
        [None, _] => [Some(gesture), None],
        [first, _] => [first, Some(gesture)],
    };
    Scene { gestures, ..scene }
}

fn play(gesture: Gesture, window: &mut Window, cx: &mut App) {
    let events = match gesture {
        Gesture::Scroll((x, y), height) => vec![PlatformInput::Scroll(ScrollEvent {
            position: point(px(x), px(y)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-height))),
            ..ScrollEvent::default()
        })],
        Gesture::Click(button, x, y) => {
            let position = point(px(x), px(y));
            vec![
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..MouseMoveEvent::default()
                }),
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position,
                    click_count: 1,
                    ..MouseDownEvent::default()
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    click_count: 1,
                    ..MouseUpEvent::default()
                }),
            ]
        }
        // Also types it, in the field that has the focus.
        Gesture::Key(key) => {
            window.dispatch_keystroke(Keystroke::parse(key).expect("a key"), cx);
            return;
        }
        Gesture::Drag((from_x, from_y), (to_x, to_y)) => {
            let to = point(px(to_x), px(to_y));
            vec![
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(from_x), px(from_y)),
                    click_count: 1,
                    ..MouseDownEvent::default()
                }),
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: to,
                    pressed_button: Some(MouseButton::Left),
                    ..MouseMoveEvent::default()
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: to,
                    click_count: 1,
                    ..MouseUpEvent::default()
                }),
            ]
        }
    };
    for event in events {
        window.dispatch_event(event, cx);
    }
}

const SCENES: [Scene; 65] = [
    scene("discussion", "done", Section::Deliveries, None),
    // These three are to see with ATLAS_CAPTURES_HEIGHT=2700.
    after(
        scene("send-threads", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 865.0, 1610.0),
    ),
    after(
        after(
            scene("thread-reply", "done", Section::Deliveries, None),
            Gesture::Click(MouseButton::Left, 940.0, 1430.0),
        ),
        Gesture::Key("k"),
    ),
    after(
        scene("only-tests", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 1315.0, 1981.0),
    ),
    after(
        scene("autonomy-tasks", "done", Section::Tasks, None),
        Gesture::Click(MouseButton::Left, 250.0, 47.0),
    ),
    after(
        scene("text-menu", "done", Section::Channels, None),
        Gesture::Click(MouseButton::Right, 700.0, 270.0),
    ),
    after(
        scene("window-menu", "done", Section::Channels, None),
        Gesture::Click(MouseButton::Right, 700.0, 330.0),
    ),
    after(
        scene("field-menu", "done", Section::Channels, None),
        Gesture::Click(MouseButton::Right, 700.0, 845.0),
    ),
    after(
        scene("options", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 1070.0, 86.0),
    ),
    after(
        scene("enlarged", "done", Section::Channels, Some("guide")),
        Gesture::Click(MouseButton::Left, 1121.0, 210.0),
    ),
    after(
        after(
            scene("next-card", "done", Section::Channels, Some("guide")),
            Gesture::Click(MouseButton::Left, 1121.0, 210.0),
        ),
        Gesture::Key("up"),
    ),
    after(
        scene("way-down", "done", Section::Channels, Some("guide")),
        Gesture::Scroll((900.0, 400.0), -500.0),
    ),
    after(
        after(
            scene("delete-channel", "done", Section::Channels, Some("export")),
            Gesture::Click(MouseButton::Right, 250.0, 210.0),
        ),
        Gesture::Click(MouseButton::Left, 330.0, 415.0),
    ),
    after(
        scene("verdict-menu", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 1259.0, 44.0),
    ),
    after(
        after(
            scene("verdict-changes", "done", Section::Deliveries, None),
            Gesture::Click(MouseButton::Left, 1259.0, 44.0),
        ),
        Gesture::Click(MouseButton::Left, 1300.0, 95.0),
    ),
    after(
        scene("assign", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 600.0, 85.0),
    ),
    scene("own-fixable", "done", Section::Deliveries, None),
    scene("own-outdated", "done", Section::Deliveries, None),
    scene("own-reviewing", "done", Section::Deliveries, None),
    // The files scroll beside their changes, with a bar of their own.
    after(
        after(
            scene("long-tree", "done", Section::Deliveries, None),
            Gesture::Scroll((900.0, 300.0), 1720.0),
        ),
        Gesture::Scroll((640.0, 500.0), 300.0),
    ),
    scene("update-offered", "done", Section::Channels, None),
    // From another tab: the button leads to the update itself.
    after(
        scene("update-opened", "done", Section::Settings(Tab::Tone), None),
        Gesture::Click(MouseButton::Left, 40.0, 696.0),
    ),
    after(
        scene("archives", "done", Section::Channels, None),
        Gesture::Click(MouseButton::Left, 200.0, 850.0),
    ),
    after(
        scene("conflict", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 280.0, 645.0),
    ),
    after(
        scene("target", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 900.0, 85.0),
    ),
    // To see with a height that shows the changes: ATLAS_CAPTURES_HEIGHT=2700.
    after(
        scene("picked-code", "done", Section::Deliveries, None),
        Gesture::Drag((920.0, 2047.0), (1050.0, 2091.0)),
    ),
    after(
        scene("scrolled", "done", Section::Deliveries, None),
        Gesture::Scroll((900.0, 300.0), 1720.0),
    ),
    // A long file folded while it is read: the sheet goes back up to its header.
    after(
        after(
            scene("folded", "done", Section::Deliveries, None),
            Gesture::Scroll((900.0, 300.0), 3000.0),
        ),
        Gesture::Click(MouseButton::Left, 1100.0, 140.0),
    ),
    // To see with ATLAS_CAPTURES_HEIGHT=2700: the wheel over the tree leaves the sheet where it is.
    after(
        scene("tree-wheel", "done", Section::Deliveries, None),
        Gesture::Scroll((550.0, 1700.0), 600.0),
    ),
    after(
        scene("far", "done", Section::Deliveries, None),
        Gesture::Scroll((900.0, 300.0), 90000.0),
    ),
    after(
        scene("one-project", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 200.0, 98.0),
    ),
    after(
        scene("commented", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 260.0, 701.0),
    ),
    after(
        scene("triage", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Left, 750.0, 82.0),
    ),
    after(
        scene("menu", "done", Section::Channels, Some("export")),
        Gesture::Click(MouseButton::Right, 250.0, 265.0),
    ),
    after(
        scene("references", "done", Section::Channels, Some("export")),
        Gesture::Click(MouseButton::Left, 1105.0, 43.0),
    ),
    after(
        scene("workflow", "done", Section::Channels, Some("export")),
        Gesture::Click(MouseButton::Left, 1270.0, 43.0),
    ),
    after(
        after(
            scene("details", "done", Section::Channels, Some("export")),
            Gesture::Click(MouseButton::Left, 1270.0, 43.0),
        ),
        Gesture::Click(MouseButton::Left, 1370.0, 240.0),
    ),
    after(
        scene("task-menu", "done", Section::Tasks, None),
        Gesture::Click(MouseButton::Right, 250.0, 190.0),
    ),
    after(
        scene("delivery-menu", "done", Section::Deliveries, None),
        Gesture::Click(MouseButton::Right, 250.0, 440.0),
    ),
    scene("folded-tasks", "done", Section::Tasks, None),
    scene("folded-deliveries", "done", Section::Deliveries, None),
    scene("new-messages", "done", Section::Channels, Some("payment")),
    scene("session-live", "done", Section::Channels, Some("export")),
    scene("session-over", "done", Section::Channels, Some("export")),
    scene("reading", "done", Section::Deliveries, None),
    scene("naming", "done", Section::Channels, Some("naming")),
    scene("report", "done", Section::Channels, Some("guide")),
    scene("deliveries", "done", Section::Deliveries, None),
    scene("usage", "done", Section::Settings(Tab::Usage), None),
    scene("habits", "done", Section::Settings(Tab::Habits), None),
    scene("tasks", "done", Section::Tasks, None),
    scene("main", "done", Section::Channels, None),
    scene("question", "done", Section::Channels, Some("payment")),
    scene("plan", "done", Section::Channels, Some("migration")),
    scene("progress", "done", Section::Channels, Some("export")),
    scene("settings", "done", Section::Settings(Tab::General), None),
    scene("settings-projects", "done", Section::Settings(Tab::Projects), None),
    scene("settings-bricks", "done", Section::Settings(Tab::Bricks), None),
    scene("settings-tools", "done", Section::Settings(Tab::Tools), None),
    scene("settings-autonomy", "done", Section::Settings(Tab::Autonomy), None),
    scene("welcome-1", "discover", Section::Channels, None),
    scene("welcome-2", "tone", Section::Channels, None),
    scene("welcome-3", "autonomy", Section::Channels, None),
    scene("welcome-4", "habits", Section::Channels, None),
    scene("welcome-5", "projects", Section::Channels, None),
];

fn machine_tools() -> Vec<ToolView> {
    let tools = json!([
        { "id": "claude", "state": "ready", "detail": "/usr/local/bin/claude" },
        { "id": "gh", "state": "ready", "detail": "jane" },
        { "id": "glab", "state": "signed-out", "detail": null },
        { "id": "caffeinate", "state": "unavailable", "detail": null },
    ]);
    serde_json::from_value(tools).expect("the tools")
}

fn capture(scene: &Scene, is_dark: bool, folder: &Path) {
    // Taller, a sheet that scrolls is seen whole.
    let height = std::env::var("ATLAS_CAPTURES_HEIGHT").ok();
    let height = height.and_then(|height| height.parse().ok()).unwrap_or(HEIGHT);
    // The platform itself only starts on the main thread, which a test never runs on.
    let text_system = Arc::new(gpui_platform_apple::AppleTextSystem::new());
    let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(()), || {
        gpui_kit::platform::current_headless_renderer()
    });
    atlas_i18n::set_current(atlas_i18n::Language::Fr);
    cx.update(|cx| {
        gpui_kit::init(cx);
        terminal::init(cx);
        theme::init(cx);
        let folded = [
            "tasks:Autonomy:Atlas",
            "tasks:Autonomy:Waiting",
            "deliveries:Some(VeryLow)",
        ];
        let folded = folded.iter().filter(|_| scene.name.starts_with("folded-"));
        cx.set_global(Preferences {
            channels_read_at: [("payment".to_owned(), ago(20))].into(),
            folded_groups: folded.map(|group| (*group).to_owned()).collect(),
            ..Preferences::default()
        });
        theme::show(is_dark, cx);
    });
    let window = cx
        .open_window(size(px(WIDTH), px(height)), |window, cx| {
            let thread: ThreadKey = scene.thread.map(str::to_owned);
            let store = cx.new(|_| {
                let mut store = Store::showing(factory(scene.onboarding), scene.section, thread);
                let mut delivery = read_delivery();
                store.jobs = Some(read_jobs(&delivery));
                store.threads = Some(read_threads(&delivery));
                if let ("only-tests", Some(Ok(detail))) = (scene.name, &mut delivery.detail) {
                    Arc::make_mut(detail).files.retain(|file| file.is_test);
                }
                let is_read = scene.name != "reading";
                store.triage = Some(ReadTriage {
                    url: delivery.url.clone(),
                    triage: is_read.then(|| Ok(read_triage())),
                });
                delivery.detail = delivery.detail.filter(|_| is_read);
                if let ("long-tree", Some(Ok(detail))) = (scene.name, &mut delivery.detail) {
                    let detail = Arc::make_mut(detail);
                    let file = detail.files.last().expect("a file").clone();
                    detail.files.extend((0..120).map(|index| {
                        let mut file = file.clone();
                        file.path = format!("src/export/format-{index}.ts");
                        file
                    }));
                }
                let own = match scene.name {
                    "own-fixable" => Some(FindingsState::Fixable),
                    "own-outdated" => Some(FindingsState::Outdated),
                    "own-reviewing" => Some(FindingsState::Renewing),
                    _ => None,
                };
                if let Some(state) = own {
                    // Alone, it is the one the view opens.
                    store.factory.deliveries.retain(|shown| shown.url == delivery.url);
                    let shown = store.factory.deliveries.first_mut();
                    let shown = shown.expect("the delivery that is read");
                    (shown.assigned, shown.findings_state) = (None, state);
                    (delivery.review, delivery.findings_state) = (None, state);
                }
                if ["discussion", "send-threads"].contains(&scene.name) {
                    store.discussion = Some((delivery.url.clone(), "talk".to_owned()));
                }
                store.delivery = Some(delivery);
                store.opened_agent_id = match scene.name {
                    "session-live" => Some("a".to_owned()),
                    "session-over" => Some("over".to_owned()),
                    _ => None,
                };
                store
            });
            cx.new(|cx| Shell::new(store, window, cx))
        })
        .expect("a window");
    let settle = |cx: &mut HeadlessAppContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(400));
        }
    };
    settle(&mut cx);
    // What the daemon and the forge of Atlas would have answered.
    window
        .update(&mut cx, |shell, _, cx| match scene.name {
            "settings-tools" => shell.show_tools(machine_tools(), cx),
            name if name.starts_with("update-") => shell.offer_update("2.1.0", cx),
            _ => {}
        })
        .expect("a window");
    settle(&mut cx);
    for gesture in scene.gestures.into_iter().flatten() {
        // What is under the pointer is only known once a frame was drawn.
        cx.capture_screenshot(window.into()).expect("a first picture");
        cx.update_window(window.into(), |_, window, cx| play(gesture, window, cx))
            .expect("a window");
        settle(&mut cx);
        // What just came fades in from the first frame that draws it, by the clock of the machine.
        cx.capture_screenshot(window.into()).expect("a second picture");
        std::thread::sleep(Duration::from_millis(200));
        cx.update_window(window.into(), |_, window, _| window.refresh())
            .expect("a window");
        settle(&mut cx);
    }
    let suffix = if is_dark { "dark" } else { "light" };
    let path = folder.join(format!("{}-{suffix}.png", scene.name));
    cx.capture_screenshot(window.into())
        .expect("a picture")
        .save(path)
        .expect("a file");
}

#[test]
#[ignore = "draws pictures to look at"]
fn captures() {
    let folder = std::env::var("ATLAS_CAPTURES").expect("ATLAS_CAPTURES names the folder of the pictures");
    let only = std::env::var("ATLAS_CAPTURES_ONLY").unwrap_or_default();
    for scene in SCENES.iter().filter(|scene| scene.name.contains(&only)) {
        for is_dark in [false, true] {
            capture(scene, is_dark, Path::new(&folder));
        }
    }
}
