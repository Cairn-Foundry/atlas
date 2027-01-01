# Boundaries

## Owns

- The conversations: the main thread, the channels, and the decisions taken there
- The tasks, their order, and what each one waits for
- The habits and the follow-ups
- The workflow of each agent, and what each step handed over
- What the user allows Atlas to do
- The notes kept for each project
- The worktrees it created

## Delegates

- **Doing the work of a step**: Claude Code, with the tools and servers the user configured there
- **Code hosting, pipelines and the merge itself**: the forge
- **The content and the status of a ticket**: the forge or Jira
- **Everything done on a repository**: the `git` of the machine, with its remotes, credentials and hooks
- **Deploying the environment of a merge request**: the pipeline of its project

## Exchanges

- Only programs of the same computer that hold a secret of Atlas can talk to the daemon.
- The forges and Jira are read again at intervals: they never call Atlas, so a change there is seen with a delay.
- A reading that fails is tried again and is not taken for a change of state.

## Never does

- **Run the code of a merge request assigned to the user**: because someone else wrote it. Only the environment its pipeline deployed is opened.
- **Move a ticket backwards, or to a status it is not sure of**: because the ticket is also read by people who do not use Atlas.
- **Remove a worktree that holds work found nowhere else**: because that work would be lost.
- **Rewrite a shipped file the user edited**: because the copy is then theirs.
- **Widen its own rights**: because that is the user's choice alone, see [autonomy](domain/autonomy.md).

## Decisions

None.
