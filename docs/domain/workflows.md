# Workflows

## Principle

An agent does one piece of work by following a workflow made of bricks. Each brick says what the step must do and what it hands over, so the next one starts from a written result. The user can change the catalogue of bricks.

## Rules

- An agent works in a worktree of its own unless the user asks for another folder. Atlas never switches the branch of the user's main folder.
- New work starts from the latest state of its base branch on the remote, or the last one known when the remote cannot be reached.
- A step that must leave everything committed does not close on uncommitted files.
- A step that handles feedback does not close while a comment has no answer, unless the user closes it themselves.
- A review that calls for fixes is done by a session that did not write the code. Fixes and reviews alternate until nothing is left at the threshold, or until the allowed passes are spent and the user decides.
- A review that nothing follows only reports.
- A step Atlas was to validate goes on as it stands when no decision comes in time.
- A brick is disabled, never deleted. New workflows no longer take it, and agents that already have it keep it.
- A brick another one needs, or without which the default workflow no longer holds, cannot be disabled.
- A shipped brick, skill or subagent follows the updates until the user edits it, and is never rewritten after that.
- A change Atlas proposes to the catalogue is written only once the user accepts it.

## Business flow

1. A channel starts an agent with the workflow that suits the work, or the default one.
2. The agent goes through its steps, each handing its result to the next.
3. The work is reviewed, and fixed until the review is clean.
4. The agent opens its merge request and ends there.

When an agent is blocked, the user answers it, resumes it, or changes what remains of its workflow.

## Out of scope

- **Following a merge request once it is open**: done with the [deliveries](deliveries.md).

## Decisions

- **An agent ends once it has shipped.** Because Atlas comes back to an open merge request by itself when something happens there, so no session has to wait for it.
- **A shipped brick is disabled rather than deleted.** Because a deleted one would come back with the next update.
