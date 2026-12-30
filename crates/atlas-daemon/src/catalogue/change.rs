// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Changes to the catalogue the orchestrator proposes: checked before the master sees them, and again when he applies them.

use crate::language::tr;
use std::path::{Component, Path};

use serde_json::json;

use crate::brick::{Brick, CacheTtl, NOTE_SECTION, catalogue_issues};
use crate::config::parse_yaml_file;
use crate::contract::{BrickInput, CatalogueChange, is_brick_id};
use crate::error::{Error, Result, refuse};
use crate::files::write_whole;
use crate::text::{slugify, without_accents};
use crate::workflow::default_workflow_issues;

use super::{
    BRICK_EXTENSION, BRICKS_DIR, CACHE_TTL_FILE, Catalogue, DISABLED_FILE, SKILL_FILE, SKILLS_DIR, SUBAGENT_EXTENSION,
    SUBAGENTS_DIR, leave_out_missing_defaults, missing_resources, read_cache_ttls, read_disabled,
};

/// Past this, a skill is not text a model wrote or copied: it is refused rather than shown.
const MAX_SKILL_BYTES: usize = 512 * 1024;
/// What a brick the master describes is handed of the work done before it.
const DESCRIBED_READS: [&str; 3] = ["qualification", "plan", "implementation"];
/// How long such a brick runs before Atlas finds it long.
const DESCRIBED_THRESHOLD_MINUTES: u32 = 20;

/// What the change does, as the master reads it in the chat: "ajouter la brique plan".
pub fn describe_change(home: &Path, catalogue: &Catalogue, change: &CatalogueChange) -> String {
    match change {
        CatalogueChange::Brick { id, .. } if catalogue.contains_key(id) => {
            tr!("remplacer la brique {id}", "replace the brick {id}")
        }
        CatalogueChange::Brick { id, .. } => tr!("ajouter la brique {id}", "add the brick {id}"),
        CatalogueChange::Skill { name, files } => {
            let verb = if home.join(SKILLS_DIR).join(name).exists() {
                tr!("remplacer", "replace")
            } else {
                tr!("installer", "install")
            };
            let count = files.len();
            let plural = if count > 1 { "s" } else { "" };
            tr!(
                "{verb} le skill {name} ({count} fichier{plural})",
                "{verb} the skill {name} ({count} file{plural})"
            )
        }
        CatalogueChange::Subagent { name, .. } => {
            let verb = if subagent_path(home, name).exists() {
                tr!("remplacer", "replace")
            } else {
                tr!("ajouter", "add")
            };
            tr!("{verb} le sous-agent {name}", "{verb} the subagent {name}")
        }
        CatalogueChange::Disable { id } => tr!("désactiver la brique {id}", "disable the brick {id}"),
        CatalogueChange::Enable { id } => tr!("réactiver la brique {id}", "enable the brick {id} again"),
    }
}

fn subagent_path(home: &Path, name: &str) -> std::path::PathBuf {
    home.join(SUBAGENTS_DIR).join(format!("{name}{SUBAGENT_EXTENSION}"))
}

fn require_name(field: &str, value: &str) -> Result<()> {
    if !is_brick_id(value) {
        refuse!(
            "{field} : lettres minuscules, chiffres et tirets ({value})",
            "{field}: lowercase letters, digits and dashes ({value})"
        );
    }
    Ok(())
}

/// A path inside the skill's folder: relative, `/`-separated, never climbing out of it.
fn is_inner_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains(':')
        && Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn require_known<'a>(catalogue: &'a Catalogue, id: &str) -> Result<&'a Brick> {
    catalogue
        .get(id)
        .ok_or_else(|| Error::refusal(tr!("brique inconnue : {id}", "unknown brick: {id}")))
}

/// Refuses the catalogue `bricks` would make, with every reason. The skills and subagents a brick
/// names are only required when it is applied: an import proposes them alongside, and the master
/// validates them first.
fn require_sound_catalogue(home: &Path, bricks: &[Brick], is_applying: bool) -> Result<()> {
    let mut issues = catalogue_issues(bricks);
    if is_applying {
        issues.extend(missing_resources(home, bricks));
    }
    if !issues.is_empty() {
        refuse!(
            "le catalogue ne tiendrait plus : {}",
            "the catalogue would no longer hold: {}",
            issues.join(" ; ")
        );
    }
    Ok(())
}

/// The brick a brick change writes, refused when its content does not hold.
fn proposed_brick(id: &str, content: &str) -> Result<Brick> {
    require_name("id", id)?;
    let brick: Brick = parse_yaml_file(content, &format!("{id}{BRICK_EXTENSION}"), Brick::validated)
        .map_err(|error| Error::refusal(error.0))?;
    if brick.id != id {
        refuse!(
            "le contenu porte l'id {}, pas {id}",
            "the content carries the id {}, not {id}",
            brick.id
        );
    }
    Ok(brick)
}

/// Refuses a change that would not hold once applied, in words the orchestrator can act on.
/// `default_steps` are the bricks of config.yml: those left in service must still follow each other.
pub fn check_change(
    home: &Path,
    catalogue: &Catalogue,
    default_steps: &[String],
    change: &CatalogueChange,
    is_applying: bool,
) -> Result<()> {
    match change {
        CatalogueChange::Brick { id, content } => {
            let mut brick = proposed_brick(id, content)?;
            brick.is_disabled = catalogue.get(id).is_some_and(|current| current.is_disabled);
            let mut bricks: Vec<Brick> = catalogue.values().filter(|known| &known.id != id).cloned().collect();
            bricks.push(brick);
            require_sound_catalogue(home, &bricks, is_applying)
        }
        CatalogueChange::Skill { name, files } => {
            require_name("name", name)?;
            if !files.contains_key(SKILL_FILE) {
                refuse!(
                    "un skill a besoin de son fichier {SKILL_FILE}",
                    "a skill needs its {SKILL_FILE} file"
                );
            }
            if let Some(path) = files.keys().find(|path| !is_inner_path(path)) {
                refuse!(
                    "chemin refusé : {path} (relatif au dossier du skill, sans ..)",
                    "path refused: {path} (relative to the folder of the skill, without ..)"
                );
            }
            let size: usize = files.values().map(String::len).sum();
            if size > MAX_SKILL_BYTES {
                refuse!(
                    "skill trop lourd : {size} octets, {MAX_SKILL_BYTES} au plus",
                    "skill too large: {size} bytes, {MAX_SKILL_BYTES} at most"
                );
            }
            Ok(())
        }
        CatalogueChange::Subagent { name, content } => {
            require_name("name", name)?;
            if content.trim().is_empty() {
                refuse!("content : texte vide", "content: empty text");
            }
            Ok(())
        }
        CatalogueChange::Disable { id } => {
            if require_known(catalogue, id)?.is_disabled {
                refuse!(
                    "la brique {id} est déjà désactivée",
                    "the brick {id} is already disabled"
                );
            }
            let bricks = with_disabled(catalogue, id, true);
            let dependents = dependents_of(id, &bricks);
            if !dependents.is_empty() {
                refuse!(
                    "la brique {id} sert encore, désactivez d'abord {} : {}",
                    "the brick {id} is still used, first disable {}: {}",
                    dependents.join(", "),
                    catalogue_issues(&bricks).join(" ; ")
                );
            }
            require_sound_catalogue(home, &bricks, is_applying)?;
            require_default_workflow(bricks, default_steps)
        }
        CatalogueChange::Enable { id } => {
            if !require_known(catalogue, id)?.is_disabled {
                refuse!(
                    "la brique {id} est déjà en service",
                    "the brick {id} is already in service"
                );
            }
            // A brick back in service may cite one disabled meanwhile: the daemon would no longer start.
            let bricks = with_disabled(catalogue, id, false);
            require_sound_catalogue(home, &bricks, is_applying)?;
            require_default_workflow(bricks, default_steps)
        }
    }
}

/// The bricks in service that cannot do without `id`, once it is disabled in `bricks`.
fn dependents_of<'a>(id: &str, bricks: &'a [Brick]) -> Vec<&'a str> {
    let is_disabled = |id: &String| bricks.iter().any(|brick| brick.id == *id && brick.is_disabled);
    let is_dependent = |brick: &&Brick| {
        let has_lost_all =
            brick.requires.iter().any(|required| required == id) && brick.requires.iter().all(is_disabled);
        !brick.is_disabled && (has_lost_all || brick.fixed_by.iter().any(|fixed_by| fixed_by == id))
    };
    let dependents = bricks.iter().filter(is_dependent);
    dependents.map(|brick| brick.id.as_str()).collect()
}

/// Refuses bricks the default workflow would not hold with: the daemon would no longer start.
fn require_default_workflow(bricks: Vec<Brick>, default_steps: &[String]) -> Result<()> {
    let catalogue: Catalogue = bricks.into_iter().map(|brick| (brick.id.clone(), brick)).collect();
    let issues = default_workflow_issues(&catalogue, default_steps);
    if !issues.is_empty() {
        refuse!(
            "le parcours par défaut ne tiendrait plus : {}",
            "the default workflow would no longer hold: {}",
            issues.join(" ; ")
        );
    }
    Ok(())
}

/// The file of a brick the master describes in the settings, under an id made from its name.
pub fn described_brick(catalogue: &Catalogue, input: &BrickInput) -> Result<CatalogueChange> {
    let id = slugify(&without_accents(&input.name));
    if input.name.trim().is_empty() || !is_brick_id(&id) {
        refuse!(
            "le nom de la brique commence par une lettre",
            "the name of the brick starts with a letter"
        );
    }
    if catalogue.contains_key(&id) {
        refuse!("la brique {id} existe déjà", "the brick {id} already exists");
    }
    let known = |ids: &[&str]| -> Vec<String> {
        let known = ids.iter().filter(|id| catalogue.contains_key(**id));
        known.map(|id| (*id).to_owned()).collect()
    };
    let mut reads = vec![NOTE_SECTION.to_owned()];
    reads.extend(known(&DESCRIBED_READS));
    let content = serde_yaml_ng::to_string(&json!({
        "id": id,
        "name": input.name.trim(),
        "description": input.description.trim(),
        "model": input.model.trim(),
        "session": id,
        "thresholdMinutes": DESCRIBED_THRESHOLD_MINUTES,
        "reads": reads,
        "approval": if input.needs_approval { "master" } else { "none" },
        "requiresCleanTree": true,
        "writes": { "result": input.result.trim() },
        "instructions": input.instructions.trim(),
    }))
    .map_err(|error| Error::refusal(error.to_string()))?;
    Ok(CatalogueChange::Brick { id, content })
}

/// The bricks of `catalogue`, with `id` put out of service or back into it.
fn with_disabled(catalogue: &Catalogue, id: &str, is_disabled: bool) -> Vec<Brick> {
    catalogue
        .values()
        .cloned()
        .map(|mut brick| {
            if brick.id == id {
                brick.is_disabled = is_disabled;
            }
            brick
        })
        .collect()
}

fn write_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(write_whole(path, content)?)
}

fn write_disabled(home: &Path, change: impl FnOnce(&mut Vec<String>)) -> Result<()> {
    let dir = home.join(BRICKS_DIR);
    let mut disabled = read_disabled(&dir).map_err(|error| Error::refusal(error.0))?;
    change(&mut disabled);
    disabled.sort();
    disabled.dedup();
    write_file(
        &dir.join(DISABLED_FILE),
        &format!("{}\n", serde_json::to_string_pretty(&disabled)?),
    )
}

/// Records the prompt cache TTL the master picks for the sessions of a brick. Not a change of the
/// catalogue: the orchestrator does not propose it.
pub fn set_cache_ttl(home: &Path, catalogue: &Catalogue, id: &str, cache_ttl: CacheTtl) -> Result<()> {
    if require_known(catalogue, id)?.watch.is_some() {
        refuse!(
            "la brique {id} n'ouvre pas de session : elle n'a pas de TTL de cache",
            "the brick {id} opens no session: it has no cache TTL"
        );
    }
    let dir = home.join(BRICKS_DIR);
    let mut cache_ttls = read_cache_ttls(&dir).map_err(|error| Error::refusal(error.0))?;
    cache_ttls.insert(id.to_owned(), cache_ttl);
    write_file(
        &dir.join(CACHE_TTL_FILE),
        &format!("{}\n", serde_json::to_string_pretty(&cache_ttls)?),
    )
}

/// Checks the change against the catalogue as it is now, then writes it in `home`.
pub fn apply_change(
    home: &Path,
    catalogue: &Catalogue,
    default_steps: &[String],
    change: &CatalogueChange,
) -> Result<()> {
    check_change(home, catalogue, default_steps, change, true)?;
    match change {
        CatalogueChange::Brick { id, content } => {
            write_file(&home.join(BRICKS_DIR).join(format!("{id}{BRICK_EXTENSION}")), content)
        }
        CatalogueChange::Skill { name, files } => {
            let dir = home.join(SKILLS_DIR).join(name);
            // The skill is replaced whole: a file the new version dropped must not linger.
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            files
                .iter()
                .try_for_each(|(path, content)| write_file(&dir.join(path), content))?;
            Ok(leave_out_missing_defaults(&home.join(SKILLS_DIR), name)?)
        }
        CatalogueChange::Subagent { name, content } => write_file(&subagent_path(home, name), content),
        CatalogueChange::Disable { id } => write_disabled(home, |disabled| disabled.push(id.clone())),
        CatalogueChange::Enable { id } => write_disabled(home, |disabled| disabled.retain(|known| known != id)),
    }
}

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;

    use super::*;
    use crate::catalogue::LiveCatalogue;
    use std::path::PathBuf;

    struct Home {
        dir: tempfile::TempDir,
        live: LiveCatalogue,
    }

    impl Home {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("home");
            crate::catalogue::tests::keep_retired_bricks(dir.path());
            let live = LiveCatalogue::load(dir.path()).expect("catalogue");
            Self { dir, live }
        }

        fn check(&self, change: &CatalogueChange) -> Result<()> {
            check_change(self.dir.path(), &self.live.current(), &default_steps(), change, false)
        }

        fn apply(&self, change: &CatalogueChange) -> Result<()> {
            apply_change(self.dir.path(), &self.live.current(), &default_steps(), change)?;
            self.live.refresh();
            Ok(())
        }

        fn describe(&self, change: &CatalogueChange) -> String {
            describe_change(self.dir.path(), &self.live.current(), change)
        }
    }

    fn default_steps() -> Vec<String> {
        ["qualification", "plan", "implementation", "tests"]
            .map(str::to_owned)
            .to_vec()
    }

    fn refusal(result: Result<()>) -> String {
        result.expect_err("refused").to_string()
    }

    fn brick_yaml(id: &str, extra: &str) -> String {
        format!(
            "id: {id}\nname: Audit\ndescription: Un audit\nmodel: opus\nsession: audit\nthresholdMinutes: 10\nwrites: {{ audit: L'audit }}\ninstructions: Audite\n{extra}"
        )
    }

    #[test]
    fn adds_a_brick_once_its_skill_is_there() {
        let home = Home::new();
        let brick = CatalogueChange::Brick {
            id: "audit".to_owned(),
            content: brick_yaml("audit", "skills: [house-style]\n"),
        };
        assert_eq!(home.describe(&brick), "ajouter la brique audit");
        // Proposed with its skill, it is shown; applied before the skill, it is refused.
        home.check(&brick).expect("proposed");
        assert!(refusal(home.apply(&brick)).contains("skills cite un skill absent de skills/ (house-style)"));

        let skill = CatalogueChange::Skill {
            name: "house-style".to_owned(),
            files: IndexMap::from([
                ("SKILL.md".to_owned(), "---\nname: house-style\n---\nStyle".to_owned()),
                ("references/rules.md".to_owned(), "Règles".to_owned()),
            ]),
        };
        assert_eq!(home.describe(&skill), "installer le skill house-style (2 fichiers)");
        home.apply(&skill).expect("skill");
        home.apply(&brick).expect("brick");
        assert_eq!(home.live.current()["audit"].skills, ["house-style"]);
        assert!(home.dir.path().join("skills/house-style/references/rules.md").is_file());
        assert_eq!(home.describe(&brick), "remplacer la brique audit");
    }

    #[test]
    fn refuses_a_brick_that_does_not_hold() {
        let home = Home::new();
        let mismatch = CatalogueChange::Brick {
            id: "audit".to_owned(),
            content: brick_yaml("other", ""),
        };
        assert_eq!(refusal(home.check(&mismatch)), "le contenu porte l'id other, pas audit");
        let broken = CatalogueChange::Brick {
            id: "audit".to_owned(),
            content: brick_yaml("audit", "requires: [ghost]\n"),
        };
        assert!(refusal(home.check(&broken)).contains("audit : requires cite une brique inconnue (ghost)"));
        let typo = CatalogueChange::Brick {
            id: "audit".to_owned(),
            content: brick_yaml("audit", "treshold: 3\n"),
        };
        assert!(refusal(home.check(&typo)).contains("treshold"));
    }

    #[test]
    fn keeps_a_skill_inside_its_folder() {
        let home = Home::new();
        let skill = |path: &str| CatalogueChange::Skill {
            name: "house-style".to_owned(),
            files: IndexMap::from([
                ("SKILL.md".to_owned(), "Style".to_owned()),
                (path.to_owned(), "x".to_owned()),
            ]),
        };
        for path in ["../escape.md", "/etc/passwd", "a\\b.md", "C:/x.md", "a/../../b.md", ""] {
            assert!(refusal(home.check(&skill(path))).starts_with("chemin refusé"), "{path}");
        }
        let without_entry = CatalogueChange::Skill {
            name: "house-style".to_owned(),
            files: IndexMap::from([("README.md".to_owned(), "x".to_owned())]),
        };
        assert_eq!(
            refusal(home.check(&without_entry)),
            "un skill a besoin de son fichier SKILL.md"
        );
    }

    #[test]
    fn disables_and_enables_a_brick_without_deleting_it() {
        let home = Home::new();
        let disable = |id: &str| CatalogueChange::Disable { id: id.to_owned() };
        // One of the default workflow goes too, unless the bricks left no longer follow each other.
        home.check(&disable("plan")).expect("disable plan");
        assert_eq!(
            refusal(home.check(&disable("implementation"))),
            "le parcours par défaut ne tiendrait plus : tests doit venir après implementation ou correction"
        );
        assert!(
            refusal(home.check(&disable("correction"))).contains("fixedBy cite une brique désactivée (correction)")
        );
        assert_eq!(refusal(home.check(&disable("ghost"))), "brique inconnue : ghost");

        home.apply(&disable("rapport")).expect("disable");
        assert!(home.live.current()["rapport"].is_disabled);
        assert!(home.dir.path().join("bricks/rapport.yml").is_file());
        assert_eq!(
            refusal(home.check(&disable("rapport"))),
            "la brique rapport est déjà désactivée"
        );

        let enable = CatalogueChange::Enable {
            id: "rapport".to_owned(),
        };
        assert_eq!(home.describe(&enable), "réactiver la brique rapport");
        home.apply(&enable).expect("enable");
        assert!(!home.live.current()["rapport"].is_disabled);
        assert_eq!(refusal(home.check(&enable)), "la brique rapport est déjà en service");

        // The watch of the merge requests needs the ship: it goes first.
        home.apply(&disable("mr-watch")).expect("disable mr-watch");
        home.apply(&disable("address-threads"))
            .expect("disable address-threads");
        home.apply(&disable("ship")).expect("disable ship");
        home.apply(&disable("review")).expect("disable review");
        home.apply(&disable("correction")).expect("disable correction");
        let enable_review = CatalogueChange::Enable {
            id: "review".to_owned(),
        };
        assert!(refusal(home.check(&enable_review)).contains("fixedBy cite une brique désactivée (correction)"));
    }

    #[test]
    fn keeps_out_the_shipped_files_a_replaced_skill_dropped() {
        let home = Home::new();
        let skill_dir = home.dir.path().join("skills/deep-review");
        let shipped: Vec<PathBuf> = std::fs::read_dir(&skill_dir)
            .expect("shipped")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| !path.ends_with(SKILL_FILE))
            .collect();
        assert!(!shipped.is_empty(), "deep-review ships more than its SKILL.md");
        let replaced = CatalogueChange::Skill {
            name: "deep-review".to_owned(),
            files: IndexMap::from([(SKILL_FILE.to_owned(), "---\nname: deep-review\n---\nRelis.".to_owned())]),
        };
        home.apply(&replaced).expect("replace");
        LiveCatalogue::load(home.dir.path()).expect("restart");
        assert!(shipped.iter().all(|path| !path.exists()), "{shipped:?}");
        assert_eq!(
            std::fs::read_to_string(skill_dir.join(SKILL_FILE)).expect("skill"),
            "---\nname: deep-review\n---\nRelis."
        );
    }

    #[test]
    fn writes_a_subagent() {
        let home = Home::new();
        let subagent = CatalogueChange::Subagent {
            name: "scribe".to_owned(),
            content: "---\nname: scribe\n---\nÉcris.".to_owned(),
        };
        assert_eq!(home.describe(&subagent), "ajouter le sous-agent scribe");
        home.apply(&subagent).expect("subagent");
        assert!(home.dir.path().join("subagents/scribe.md").is_file());
        assert_eq!(home.describe(&subagent), "remplacer le sous-agent scribe");
    }
}
