// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The projects the orchestrator can launch agents in, and their memory: notes every later agent
//! of a project reads at the start of its session, plus notes that hold for every project.

use crate::language::tr;
use std::path::Path;

use tokio::sync::broadcast;

use crate::contract::{
    CreateAgentInput, ProjectSummary, ProjectView, RepoInput, RepoView, inline_issues, parse_repo_command,
    parse_repo_note,
};
use crate::error::{Error, Result, refuse};
use crate::service::Event;
use crate::store::{RepoRecord, Store};

const GLOBAL_NOTES_KEY: &str = "notes.global";
/// Repositories offered at once: past those, the master picks the folder.
const MAX_FOUND: usize = 8;

/// Where a new agent works: the main repository, the branch its work starts from, and the other
/// projects the same work spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRepo {
    pub path: String,
    pub base_branch: Option<String>,
    pub secondaries: Vec<RepoView>,
}

/// The ticket prefix: `CAIRN-123` gives `CAIRN`.
pub fn ticket_prefix(ticket_ref: &str) -> String {
    let Some((prefix, _)) = ticket_ref.split_once('-') else {
        return String::new();
    };
    let mut chars = prefix.chars();
    let is_prefix = chars.next().is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_');
    if is_prefix {
        prefix.to_uppercase()
    } else {
        String::new()
    }
}

fn folder_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

/// A project reference reduced to its letters and digits: "Harbor Tools" and "harbor-tools" meet.
fn comparable(reference: &str) -> String {
    folder_name(reference.trim())
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

fn parse_note(note: &str) -> Result<String> {
    parse_repo_note(note).map_err(|reason| Error::refusal(tr!("note refusée : {reason}", "note refused: {reason}")))
}

fn checked_command(command: Option<&str>) -> Result<Option<String>> {
    let refused = |reason| Error::refusal(tr!("commande refusée : {reason}", "command refused: {reason}"));
    command
        .map(|command| parse_repo_command(command).map_err(refused))
        .transpose()
}

/// Valid notes, each kept once.
fn parse_notes(notes: &[String]) -> Result<Vec<String>> {
    let mut parsed: Vec<String> = Vec::new();
    for note in notes {
        let note = parse_repo_note(note)
            .map_err(|reason| Error::refusal(tr!("notes refusées : {reason}", "notes refused: {reason}")))?;
        if !parsed.contains(&note) {
            parsed.push(note);
        }
    }
    Ok(parsed)
}

/// A remote URL fit to be shown: `https://user:token@host` loses what stands before the host. The
/// short ssh form `git@host:path` carries no secret and is kept as it is.
fn without_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}{path}")
}

#[derive(Clone)]
pub struct ProjectRegistry {
    store: Store,
    /// Tells the clients when a project is declared or removed.
    events: broadcast::Sender<Event>,
}

/// Whether two spellings name the same folder: git writes `C:/x/repo` on Windows where the master
/// may type `C:\x\repo`, and a trailing separator changes nothing. Windows paths ignore case.
fn is_same_folder(left: &str, right: &str) -> bool {
    let spelling = |path: &str| {
        let path = path.replace('\\', "/");
        let path = path.trim_end_matches('/').to_owned();
        if cfg!(windows) { path.to_lowercase() } else { path }
    };
    spelling(left) == spelling(right)
}

impl ProjectRegistry {
    pub fn new(store: Store, events: broadcast::Sender<Event>) -> Self {
        Self { store, events }
    }

    pub fn list(&self) -> Result<Vec<RepoView>> {
        self.store.list_repos()
    }

    /// Every project with what the settings show of it. A project whose folder is gone stays listed.
    pub async fn views(&self) -> Result<Vec<ProjectView>> {
        let repos = self.list()?;
        let agents = self.store.list_agents(false)?;
        let paths: Vec<String> = repos.iter().map(|repo| repo.path.clone()).collect();
        let remote_urls = tokio::task::spawn_blocking(move || {
            paths
                .iter()
                .map(|path| foundry_git::remote_url(path, "origin").map(|url| without_credentials(&url)))
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|error| Error::internal(error.to_string()))?;
        Ok(repos
            .into_iter()
            .zip(remote_urls)
            .map(|(repo, remote_url)| {
                let agent_count = agents
                    .iter()
                    .filter(|agent| {
                        is_same_folder(&agent.repo_path, &repo.path)
                            || agent
                                .workspaces
                                .iter()
                                .any(|workspace| is_same_folder(&workspace.repo_path, &repo.path))
                    })
                    .count();
                ProjectView {
                    name: repo.name,
                    path: repo.path,
                    remote_url,
                    base_branch: repo.base_branch,
                    agent_count: u32::try_from(agent_count).unwrap_or(u32::MAX),
                    notes: repo.notes,
                }
            })
            .collect())
    }

    pub fn find_by_path(&self, path: &str) -> Result<Option<RepoView>> {
        Ok(self.list()?.into_iter().find(|repo| is_same_folder(&repo.path, path)))
    }

    /// The project an agent or the master means by `reference`: its name, its path, or the name of
    /// its folder, which is how a repository is called on the machine. Case, dashes and spaces do
    /// not count.
    pub fn find_by_reference(&self, reference: &str) -> Result<Option<RepoView>> {
        let wanted = comparable(reference);
        let repos = self.list()?;
        let exact = repos
            .iter()
            .position(|repo| repo.name == reference || repo.path == reference);
        let close = || {
            repos
                .iter()
                .position(|repo| comparable(&repo.name) == wanted || comparable(folder_name(&repo.path)) == wanted)
        };
        Ok(exact.or_else(close).map(|index| repos[index].clone()))
    }

    fn known_names(&self) -> Result<String> {
        let names: Vec<String> = self.list()?.into_iter().map(|repo| repo.name).collect();
        Ok(if names.is_empty() {
            tr!("aucun", "none")
        } else {
            names.join(", ")
        })
    }

    pub fn require(&self, name: &str) -> Result<RepoView> {
        match self.store.get_repo(name)? {
            Some(repo) => Ok(repo),
            None => refuse!(
                "projet inconnu : {name}. Projets connus : {}",
                "unknown project: {name}. Known projects: {}",
                self.known_names()?
            ),
        }
    }

    /// Registers a project the orchestrator can launch agents in; the path must be a git repository.
    pub async fn add(&self, input: RepoInput) -> Result<RepoView> {
        let input = input
            .validated()
            .map_err(|issues| Error::refusal(inline_issues(&issues, false)))?;
        let path = input.path.clone();
        let root = tokio::task::spawn_blocking(move || foundry_git::repository_root(&path))
            .await
            .map_err(|error| Error::internal(error.to_string()))?;
        let Some(root) = root else {
            refuse!("{} n'est pas un dépôt git", "{} is not a git repository", input.path);
        };
        let repo = self.store.save_repo(&RepoRecord {
            name: input.name,
            path: root,
            ticket_prefixes: input.ticket_prefixes,
            base_branch: input.base_branch,
        })?;
        // Told as soon as the project is saved: a note or a setup refused below leaves it declared.
        // No client listening is not a failure.
        let _ = self.events.send(Event::Projects);
        for note in &input.notes {
            self.add_note(&repo.name, note)?;
        }
        if let Some(setup) = input.setup {
            self.set_setup(&repo.name, setup.as_deref())?;
        }
        if let Some(preview) = input.preview {
            self.set_preview(&repo.name, preview.as_deref())?;
        }
        self.require(&repo.name)
    }

    /// The repositories Claude Code already worked in, by its state file, that are not declared yet:
    /// the last ones used first.
    pub fn found(&self, state_path: &Path) -> Result<Vec<ProjectSummary>> {
        let Ok(state) = std::fs::read_to_string(state_path) else {
            return Ok(Vec::new());
        };
        let state: serde_json::Value = serde_json::from_str(&state)?;
        let declared = self.list()?;
        let mut found: Vec<_> = state["projects"]
            .as_object()
            .into_iter()
            .flat_map(serde_json::Map::keys)
            .filter(|path| !declared.iter().any(|repo| is_same_folder(&repo.path, path)))
            .filter_map(|path| {
                // A worktree has a file there: only the repository itself is offered.
                let git = Path::new(path).join(".git");
                let used_at = git.join("index").metadata().ok()?.modified().ok()?;
                git.is_dir().then(|| (used_at, path.clone()))
            })
            .collect();
        found.sort_by_key(|(used_at, _)| std::cmp::Reverse(*used_at));
        Ok(found
            .into_iter()
            .take(MAX_FOUND)
            .map(|(_, path)| ProjectSummary {
                name: folder_name(&path).to_owned(),
                path,
            })
            .collect())
    }

    /// Declares the repository of a folder the master picked, named after it.
    pub async fn add_folder(&self, path: &str) -> Result<RepoView> {
        let folder = path.to_owned();
        let root = tokio::task::spawn_blocking(move || foundry_git::repository_root(&folder))
            .await
            .map_err(|error| Error::internal(error.to_string()))?;
        let path = root.unwrap_or_else(|| path.to_owned());
        // Saved again it would lose what the master told of it.
        if let Some(repo) = self.find_by_path(&path)? {
            return Ok(repo);
        }
        let base: String = folder_name(&path)
            .chars()
            .map(|character| {
                let is_kept = character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-');
                if is_kept { character } else { '-' }
            })
            .collect();
        let mut name = base.clone();
        let mut number = 2;
        while self.store.get_repo(&name)?.is_some() {
            name = format!("{base}-{number}");
            number += 1;
        }
        self.add(RepoInput {
            name,
            path,
            ..RepoInput::default()
        })
        .await
    }

    /// Takes away a project the master unticks, unless it would lose what was noted about it.
    pub fn untick(&self, name: &str) -> Result<()> {
        if !self.require(name)?.notes.is_empty() {
            refuse!(
                "{name} a une mémoire, qui serait perdue. Demandez-moi de le retirer si c'est voulu",
                "{name} has a memory, which would be lost. Ask me to remove it if you mean it"
            );
        }
        self.remove(name)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        if !self.store.remove_repo(name)? {
            refuse!("projet inconnu : {name}", "unknown project: {name}");
        }
        let _ = self.events.send(Event::Projects);
        Ok(())
    }

    /// The projects a launch targets, the main one first: the repository it names by path (declared
    /// or not), else the projects it names, else the one declaring the prefix of its ticket.
    pub fn resolve_for_launch(&self, input: &CreateAgentInput) -> Result<LaunchRepo> {
        if let Some(path) = &input.repo_path {
            let base_branch = self.find_by_path(path)?.and_then(|repo| repo.base_branch);
            return Ok(LaunchRepo {
                path: path.clone(),
                base_branch,
                secondaries: Vec::new(),
            });
        }
        if let Some(names) = &input.repos {
            let mut repos: Vec<RepoView> = Vec::new();
            for name in names {
                let repo = self.require(name)?;
                if let Some(twin) = repos.iter().find(|other| is_same_folder(&other.path, &repo.path)) {
                    refuse!(
                        "les projets {} et {name} désignent le même dépôt",
                        "the projects {} and {name} name the same repository",
                        twin.name
                    );
                }
                repos.push(repo);
            }
            if !repos.is_empty() {
                let main = repos.remove(0);
                return Ok(LaunchRepo {
                    path: main.path,
                    base_branch: main.base_branch,
                    secondaries: repos,
                });
            }
        }
        let prefix = ticket_prefix(&input.ticket_ref);
        let mut matches: Vec<RepoView> = self
            .list()?
            .into_iter()
            .filter(|repo| {
                repo.ticket_prefixes
                    .iter()
                    .any(|candidate| candidate.to_uppercase() == prefix)
            })
            .collect();
        match matches.len() {
            1 => {
                let repo = matches.remove(0);
                Ok(LaunchRepo {
                    path: repo.path,
                    base_branch: repo.base_branch,
                    secondaries: Vec::new(),
                })
            }
            0 => refuse!(
                "aucun projet ne déclare le préfixe {}. Projets connus : {}. Précise le projet, ou ajoute-le avec add_repo.",
                "no project declares the prefix {}. Known projects: {}. Name the project, or add it with add_repo.",
                if prefix.is_empty() {
                    tr!("(vide)", "(empty)")
                } else {
                    prefix
                },
                self.known_names()?
            ),
            _ => {
                let names: Vec<String> = matches.into_iter().map(|repo| repo.name).collect();
                refuse!(
                    "plusieurs projets déclarent ce préfixe : {}. Précise le projet.",
                    "several projects declare this prefix: {}. Name the project.",
                    names.join(", ")
                )
            }
        }
    }

    /// Notes that hold for every project, present and future.
    pub fn list_global_notes(&self) -> Result<Vec<String>> {
        Ok(match self.store.get_value(GLOBAL_NOTES_KEY)? {
            Some(source) => serde_json::from_str(&source)?,
            None => Vec::new(),
        })
    }

    /// Rewrites the notes common to every project.
    pub fn set_global_notes(&self, notes: &[String]) -> Result<Vec<String>> {
        self.store
            .set_value(GLOBAL_NOTES_KEY, &serde_json::to_string(&parse_notes(notes)?)?)?;
        self.list_global_notes()
    }

    pub fn add_global_note(&self, note: &str) -> Result<Vec<String>> {
        let mut notes = self.list_global_notes()?;
        notes.push(parse_note(note)?);
        self.set_global_notes(&notes)
    }

    /// Adds one line to a project's memory; a line it already holds changes nothing.
    pub fn add_note(&self, name: &str, note: &str) -> Result<RepoView> {
        let repo = self.require(name)?;
        let parsed = parse_note(note)?;
        if repo.notes.contains(&parsed) {
            return Ok(repo);
        }
        let mut notes = repo.notes;
        notes.push(parsed);
        self.set_notes(name, &notes)
    }

    /// Sets the command Atlas runs in each new worktree of the project to install its dependencies; none removes it.
    pub fn set_setup(&self, name: &str, setup: Option<&str>) -> Result<RepoView> {
        self.require(name)?;
        self.store.set_repo_setup(name, checked_command(setup)?.as_deref())?;
        self.require(name)
    }

    /// Sets the command that runs the application of the project from the folder of an agent; none removes it.
    pub fn set_preview(&self, name: &str, preview: Option<&str>) -> Result<RepoView> {
        self.require(name)?;
        self.store
            .set_repo_preview(name, checked_command(preview)?.as_deref())?;
        self.require(name)
    }

    /// Rewrites a project's memory, to correct or drop notes.
    pub fn set_notes(&self, name: &str, notes: &[String]) -> Result<RepoView> {
        self.require(name)?;
        self.store.set_repo_notes(name, &parse_notes(notes)?)?;
        self.require(name)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::clock::tests::TestClock;
    use crate::testing::{git, refusal};

    #[test]
    fn finds_a_folder_whatever_its_separators() {
        assert!(is_same_folder("C:/x/repo", "C:\\x\\repo\\"));
        assert!(is_same_folder("/repos/shop/", "/repos/shop"));
        assert!(!is_same_folder("/repos/shop", "/repos/shop-web"));
    }

    #[tokio::test]
    async fn offers_the_repositories_claude_code_knows_and_declares_the_one_picked() {
        let dir = tempfile::tempdir().expect("dir");
        let repository = |name: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path).expect("folder");
            git(&path, &["init", "-q"]);
            std::fs::write(path.join(".git/index"), "").expect("index");
            path.canonicalize().expect("path").to_string_lossy().into_owned()
        };
        let (shop, other) = (repository("my shop"), repository("other/my shop"));
        let worktree = dir.path().join("worktree");
        std::fs::create_dir_all(&worktree).expect("folder");
        std::fs::write(worktree.join(".git"), "gitdir: elsewhere").expect("worktree");
        let projects: serde_json::Map<_, _> = [&shop, &other, &worktree.to_string_lossy().into_owned()]
            .into_iter()
            .chain([&"/gone".to_owned()])
            .map(|path| (path.clone(), serde_json::json!({})))
            .collect();
        let state_path = dir.path().join("claude.json");
        std::fs::write(&state_path, serde_json::json!({ "projects": projects }).to_string()).expect("state");

        let registry = registry();
        let found = registry.found(&state_path).expect("found");
        assert_eq!(found.len(), 2);
        assert_eq!(registry.add_folder(&shop).await.expect("shop").name, "my-shop");
        assert_eq!(registry.add_folder(&other).await.expect("other").name, "my-shop-2");
        assert_eq!(registry.add_folder(&shop).await.expect("again").name, "my-shop");
        assert!(registry.found(&state_path).expect("found").is_empty());

        registry.add_note("my-shop", "Tests need the database").expect("note");
        assert!(refusal(registry.untick("my-shop")).contains("mémoire"));
        registry.untick("my-shop-2").expect("unticked");
        assert_eq!(registry.found(&state_path).expect("found")[0].path, other);
    }

    #[test]
    fn hides_the_credentials_of_a_remote_url_and_nothing_else() {
        for (url, shown) in [
            (
                "https://user:token@forge.test/team/shop.git",
                "https://forge.test/team/shop.git",
            ),
            ("https://token@forge.test:8443", "https://forge.test:8443"),
            ("https://user:p@ss@forge.test/shop", "https://forge.test/shop"),
            ("https://forge.test/team/@shop", "https://forge.test/team/@shop"),
            ("git@forge.test:team/shop.git", "git@forge.test:team/shop.git"),
            ("/repos/shop.git", "/repos/shop.git"),
        ] {
            assert_eq!(without_credentials(url), shown);
        }
    }

    fn registry() -> ProjectRegistry {
        let store = Store::in_memory(TestClock::new().clock()).expect("store");
        for (name, path, prefix) in [
            ("shop", "/repos/shop-api", "SHOP"),
            ("dock-cli", "/repos/harbor-tools", "DOCK"),
        ] {
            let repo = RepoRecord {
                name: name.into(),
                path: path.into(),
                ticket_prefixes: vec![prefix.into()],
                base_branch: Some("main".into()),
            };
            store.save_repo(&repo).expect("repo");
        }
        ProjectRegistry::new(store, broadcast::channel(8).0)
    }

    fn launch(ticket_ref: &str) -> CreateAgentInput {
        CreateAgentInput {
            ticket_ref: ticket_ref.to_owned(),
            ..CreateAgentInput::default()
        }
    }

    #[test]
    fn reads_the_prefix_of_a_ticket() {
        assert_eq!(ticket_prefix("cairn-123"), "CAIRN");
        assert_eq!(ticket_prefix("SHOP_2-9-x"), "SHOP_2");
        assert_eq!(ticket_prefix("review de la MR"), "");
        assert_eq!(ticket_prefix("9X-1"), "");
    }

    #[test]
    fn finds_a_project_by_name_path_or_folder_whatever_the_spelling() {
        let registry = registry();
        let name = |reference: &str| {
            registry
                .find_by_reference(reference)
                .expect("find")
                .map(|repo| repo.name)
        };
        assert_eq!(name("shop").as_deref(), Some("shop"));
        assert_eq!(name("/repos/shop-api").as_deref(), Some("shop"));
        assert_eq!(name("Harbor Tools").as_deref(), Some("dock-cli"));
        assert_eq!(name("DOCK_CLI").as_deref(), Some("dock-cli"));
        assert_eq!(name("elsewhere"), None);
    }

    #[test]
    fn resolves_a_launch_by_path_then_name_then_ticket_prefix() {
        let registry = registry();
        let by_path = CreateAgentInput {
            repo_path: Some("/anywhere".into()),
            ..launch("X-1")
        };
        assert_eq!(
            registry.resolve_for_launch(&by_path).expect("path"),
            LaunchRepo {
                path: "/anywhere".into(),
                base_branch: None,
                secondaries: Vec::new(),
            }
        );
        let by_name = CreateAgentInput {
            repos: Some(vec!["dock-cli".into()]),
            ..launch("SHOP-1")
        };
        assert_eq!(
            registry.resolve_for_launch(&by_name).expect("name").path,
            "/repos/harbor-tools"
        );
        assert_eq!(
            registry.resolve_for_launch(&launch("shop-12")).expect("prefix").path,
            "/repos/shop-api"
        );
    }

    #[test]
    fn orders_the_projects_of_a_launch_and_refuses_an_unknown_or_repeated_one() {
        let registry = registry();
        let named = |names: &[&str]| CreateAgentInput {
            repos: Some(names.iter().map(|name| (*name).to_owned()).collect()),
            ..launch("X-1")
        };
        let resolved = registry
            .resolve_for_launch(&named(&["dock-cli", "shop"]))
            .expect("both");
        let secondaries: Vec<&str> = resolved.secondaries.iter().map(|repo| repo.name.as_str()).collect();
        assert_eq!(
            (resolved.path.as_str(), secondaries),
            ("/repos/harbor-tools", vec!["shop"])
        );
        assert!(
            refusal(registry.resolve_for_launch(&named(&["shop", "ghost"]))).starts_with("projet inconnu : ghost.")
        );
        let alias = RepoRecord {
            name: "shop-alias".into(),
            path: "/repos/shop-api/".into(),
            ticket_prefixes: Vec::new(),
            base_branch: None,
        };
        registry.store.save_repo(&alias).expect("alias");
        assert_eq!(
            refusal(registry.resolve_for_launch(&named(&["shop", "shop-alias"]))),
            "les projets shop et shop-alias désignent le même dépôt"
        );
    }

    #[test]
    fn refuses_a_launch_no_project_or_several_projects_claim() {
        let registry = registry();
        assert_eq!(
            refusal(registry.resolve_for_launch(&launch("OTHER-1"))),
            "aucun projet ne déclare le préfixe OTHER. Projets connus : dock-cli, shop. Précise le projet, ou ajoute-le avec add_repo."
        );
        assert!(refusal(registry.resolve_for_launch(&launch("libre"))).contains("le préfixe (vide)"));
        let twin = RepoRecord {
            name: "shop-web".into(),
            path: "/repos/shop-web".into(),
            ticket_prefixes: vec!["SHOP".into()],
            base_branch: None,
        };
        registry.store.save_repo(&twin).expect("twin");
        assert_eq!(
            refusal(registry.resolve_for_launch(&launch("SHOP-1"))),
            "plusieurs projets déclarent ce préfixe : shop, shop-web. Précise le projet."
        );
    }

    #[test]
    fn keeps_each_note_once_and_refuses_a_note_on_several_lines() {
        let registry = registry();
        registry.add_note("shop", " host is api.test ").expect("note");
        assert_eq!(
            registry.add_note("shop", "host is api.test").expect("again").notes,
            ["host is api.test"]
        );
        assert_eq!(
            refusal(registry.add_note("shop", "two\nlines")),
            "note refusée : une seule ligne"
        );
        assert!(
            refusal(registry.add_note("ghost", "x"))
                .starts_with("projet inconnu : ghost. Projets connus : dock-cli, shop")
        );
        assert_eq!(
            registry
                .set_notes("shop", &["a".into(), "a".into(), "b".into()])
                .expect("set")
                .notes,
            ["a", "b"]
        );
    }

    #[test]
    fn keeps_notes_for_every_project_apart() {
        let registry = registry();
        assert!(registry.list_global_notes().expect("empty").is_empty());
        registry.add_global_note("commits en anglais").expect("add");
        assert_eq!(
            registry.add_global_note("commits en anglais").expect("again"),
            ["commits en anglais"]
        );
        assert!(registry.set_global_notes(&[]).expect("clear").is_empty());
    }

    #[test]
    fn sets_and_removes_the_setup_command() {
        let registry = registry();
        assert_eq!(
            registry
                .set_setup("shop", Some(" pnpm install "))
                .expect("set")
                .setup
                .as_deref(),
            Some("pnpm install")
        );
        assert_eq!(
            refusal(registry.set_setup("shop", Some("a\nb"))),
            "commande refusée : une seule ligne"
        );
        assert_eq!(registry.set_setup("shop", None).expect("remove").setup, None);
    }

    #[tokio::test]
    async fn tells_the_clients_when_a_project_is_declared_or_removed() {
        let registry = registry();
        let mut events = registry.events.subscribe();
        let dir = tempfile::tempdir().expect("dir");
        git(dir.path(), &["init", "--quiet"]);
        let input = RepoInput {
            name: "new".into(),
            path: dir.path().to_string_lossy().into_owned(),
            ..RepoInput::default()
        };
        registry.add(input).await.expect("added");
        assert!(matches!(events.try_recv(), Ok(Event::Projects)));
        registry.remove("new").expect("removed");
        assert!(matches!(events.try_recv(), Ok(Event::Projects)));
        refusal(registry.remove("new"));
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn adds_a_project_at_the_root_of_its_repository_and_refuses_a_plain_folder() {
        let registry = registry();
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let input = |path: &Path| RepoInput {
            name: "new".into(),
            path: path.to_string_lossy().into_owned(),
            notes: vec!["note".into()],
            ..RepoInput::default()
        };
        assert!(refusal(registry.add(input(root)).await).ends_with("n'est pas un dépôt git"));
        git(root, &["init", "--quiet"]);
        // As git reports it, which is not how the system spells a temporary folder.
        let root = PathBuf::from(git(root, &["rev-parse", "--show-toplevel"]));
        std::fs::create_dir(root.join("sub")).expect("sub");
        let added = registry.add(input(&root.join("sub"))).await.expect("added");
        assert_eq!(
            (added.path.as_str(), added.notes.as_slice()),
            (root.to_str().expect("utf8"), ["note".to_owned()].as_slice())
        );
        assert_eq!(
            refusal(
                registry
                    .add(RepoInput {
                        name: "a b".into(),
                        ..input(&root)
                    })
                    .await
            ),
            "nom : lettres, chiffres, point, tiret, souligné"
        );
    }
}
