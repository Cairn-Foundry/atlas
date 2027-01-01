# Deliveries

## Principle

Deliveries gather the merge requests the user has to read: those of the agents, and those assigned to the user or waiting for their review. Each one is read, tried, discussed, approved and merged in Atlas, the riskiest told apart from the harmless.

## Rules

- The risk starts from what the changes touch. The reviewer can raise it, never lower it, and it is unknown until the last commit was read.
- An approval or a merge applies to the commit the user read, and is refused when the merge request moved since.
- A merge request is not merged while an agent works on it.
- An approval is passed on to the forge. When the forge refuses it, it stands in Atlas only.
- Atlas approves by itself only when the user allowed it, for low-risk work whose review is clean and that nothing blocks, and never for work from outside. Until allowed, it only shows what it would have approved.
- Feedback is handed to an agent once its author agent is done, no pipeline runs and the reviewers are quiet. The same feedback is never handed over twice.
- After the allowed rounds of feedback, Atlas tells the user what is left instead of going on.
- The feedback on a merge request the user opened without Atlas becomes a proposed task.
- A merge request assigned to the user is reviewed in a channel of its own, and again when it changes. The report stays in Atlas until the user publishes it.
- A ticket only moves forward, and only to a status Atlas recognises without doubt.
- A ticket is done only when everything launched for it is merged and nothing more is about to start in its channel.

## Business flow

1. A merge request arrives, from an agent or from someone else, with its risk and the findings of its review.
2. The user reads it, tries it, and discusses what should change; the channel has it changed.
3. Atlas handles the feedback and the failed pipelines that come meanwhile.
4. The user approves and merges, or leaves it to a colleague.
5. The ticket, the task and the channel close with it.

## Out of scope

- **Running the code of someone else's merge request**: not done, see [boundaries](../boundaries.md).

## Decisions

- **Before approving alone, Atlas shows how often it would have decided as the user did.** Because the user can then judge it on facts before allowing it.
